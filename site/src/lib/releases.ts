export interface PlatformAsset {
  primaryUrl: string;
  githubUrl: string;
}

export interface DownloadLinks {
  readonly windows: PlatformAsset;
  readonly macArm: PlatformAsset;
}

export interface LatestReleaseInfo {
  version: string;
  links: DownloadLinks;
}

const REPO = "henjicc/say-it";
const GITHUB_LATEST_API = `https://api.github.com/repos/${REPO}/releases/latest`;
const GITHUB_LATEST_PAGE = `https://github.com/${REPO}/releases/latest`;
const CNB_WINDOWS_ASSET = "SayIt-x64-setup.exe";
const CNB_MAC_ARM_ASSET = "SayIt-arm64.dmg";

export const REPO_LINKS = {
  github: `https://github.com/${REPO}`,
  releases: `https://github.com/${REPO}/releases`,
  changelog: `https://github.com/${REPO}/blob/main/CHANGELOG.md`,
  plugins: `https://github.com/${REPO}/blob/main/.codex/skills/adapt-sayit-provider/references/plugin-api.md`,
} as const;

export const DOWNLOAD_LINKS: DownloadLinks = {
  windows: {
    primaryUrl: `https://cnb.cool/${REPO}/-/releases/download/latest/${CNB_WINDOWS_ASSET}`,
    githubUrl: GITHUB_LATEST_PAGE,
  },
  macArm: {
    primaryUrl: `https://cnb.cool/${REPO}/-/releases/download/latest/${CNB_MAC_ARM_ASSET}`,
    githubUrl: GITHUB_LATEST_PAGE,
  },
};

function normalizeVersionFromTag(tagName: unknown): string | null {
  if (typeof tagName !== "string") return null;
  const trimmed = tagName.trim().replace(/^v/i, "");
  return /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(trimmed) ? trimmed : null;
}

function safeGithubAssetUrl(url: unknown): string | null {
  if (typeof url !== "string") return null;
  const trimmed = url.trim();
  return trimmed.startsWith(`https://github.com/${REPO}/releases/download/`) ? trimmed : null;
}

export async function fetchLatestRelease(signal?: AbortSignal): Promise<LatestReleaseInfo | null> {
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
      assets?: Array<{ name?: unknown; browser_download_url?: unknown }>;
    };
    if (data.draft || data.prerelease) return null;
    const version = normalizeVersionFromTag(data.tag_name);
    if (!version) return null;

    const expectedWin = `SayIt_${version}_x64-setup.exe`;
    const expectedMac = `SayIt_${version}_arm64.dmg`;
    let windowsGithubUrl: string | null = null;
    let macArmGithubUrl: string | null = null;
    for (const asset of data.assets ?? []) {
      const url = safeGithubAssetUrl(asset?.browser_download_url);
      if (!url) continue;
      if (asset?.name === expectedWin) windowsGithubUrl = url;
      if (asset?.name === expectedMac) macArmGithubUrl = url;
    }
    if (!windowsGithubUrl && !macArmGithubUrl) {
      return null;
    }

    return {
      version,
      links: {
        windows: {
          primaryUrl: DOWNLOAD_LINKS.windows.primaryUrl,
          githubUrl: windowsGithubUrl ?? GITHUB_LATEST_PAGE,
        },
        macArm: {
          primaryUrl: DOWNLOAD_LINKS.macArm.primaryUrl,
          githubUrl: macArmGithubUrl ?? GITHUB_LATEST_PAGE,
        },
      },
    };
  } catch {
    // 网络受限、API 限流或请求中止时静默回退：CNB 按钮继续直连下载，GitHub 按钮跳最新 Release 页面
    return null;
  }
}

export function detectPlatform(): "mac" | "win" {
  if (typeof navigator === "undefined") return "win";
  const ua = navigator.userAgent || "";
  if (/Mac/i.test(ua) && !/iPhone|iPad/i.test(ua)) return "mac";
  return "win";
}
