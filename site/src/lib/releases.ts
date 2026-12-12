export interface PlatformAsset {
  primaryUrl: string;
  githubUrl: string;
}

const REPO = "henjicc/say-it";
const GITHUB_LATEST_API = `https://api.github.com/repos/${REPO}/releases/latest`;
const FIXED_WINDOWS_ASSET = "SayIt-x64-setup.exe";
const FIXED_MAC_ARM_ASSET = "SayIt-arm64.dmg";

export const REPO_LINKS = {
  github: `https://github.com/${REPO}`,
  releases: `https://github.com/${REPO}/releases`,
  changelog: `https://github.com/${REPO}/blob/main/CHANGELOG.md`,
  plugins: `https://github.com/${REPO}/blob/main/.codex/skills/adapt-sayit-provider/references/plugin-api.md`,
} as const;

export const DOWNLOAD_LINKS: {
  readonly windows: PlatformAsset;
  readonly macArm: PlatformAsset;
} = {
  windows: {
    primaryUrl: `https://cnb.cool/${REPO}/-/releases/download/latest/${FIXED_WINDOWS_ASSET}`,
    githubUrl: `https://github.com/${REPO}/releases/latest/download/${FIXED_WINDOWS_ASSET}`,
  },
  macArm: {
    primaryUrl: `https://cnb.cool/${REPO}/-/releases/download/latest/${FIXED_MAC_ARM_ASSET}`,
    githubUrl: `https://github.com/${REPO}/releases/latest/download/${FIXED_MAC_ARM_ASSET}`,
  },
};

function normalizeVersionFromTag(tagName: unknown): string | null {
  if (typeof tagName !== "string") return null;
  const trimmed = tagName.trim().replace(/^v/i, "");
  return /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(trimmed) ? trimmed : null;
}

export async function fetchLatestVersion(signal?: AbortSignal): Promise<string | null> {
  try {
    const response = await fetch(GITHUB_LATEST_API, {
      signal,
      headers: { Accept: "application/vnd.github+json" },
    });
    if (!response.ok) return null;
    const data = (await response.json()) as {
      tag_name?: unknown;
      draft?: unknown;
      prerelease?: unknown;
      assets?: Array<{ name?: unknown }>;
    };
    if (data.draft || data.prerelease) return null;
    const version = normalizeVersionFromTag(data.tag_name);
    if (!version) return null;

    // 仅当正式版已接入固定直链资产时展示对应版本号，避免旧版本（如 v0.4.0）错配新官网
    const assetNames = new Set(
      (data.assets ?? [])
        .map((item) => (typeof item?.name === "string" ? item.name : ""))
        .filter(Boolean),
    );
    if (!assetNames.has(FIXED_WINDOWS_ASSET) && !assetNames.has(FIXED_MAC_ARM_ASSET)) {
      return null;
    }

    return version;
  } catch {
    // 网络受限、API 限流或请求中止时静默回退，下载按钮仍直接走 CNB / GitHub 永久固定直链
    return null;
  }
}

export function detectPlatform(): "mac" | "win" {
  if (typeof navigator === "undefined") return "win";
  const ua = navigator.userAgent || "";
  if (/Mac/i.test(ua) && !/iPhone|iPad/i.test(ua)) return "mac";
  return "win";
}
