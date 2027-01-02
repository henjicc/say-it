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
const CNB_LATEST_SCRIPT_URL = `https://cnb.cool/${REPO}/-/releases/download/update-manifest/latest.js`;
const CNB_DOWNLOAD_PREFIX = `https://cnb.cool/${REPO}/-/releases/download/`;
const GITHUB_DOWNLOAD_PREFIX = `https://github.com/${REPO}/releases/download/`;
const GITHUB_LATEST_DOWNLOAD_PREFIX = `https://github.com/${REPO}/releases/latest/download/`;
const WINDOWS_ALIAS_ASSET = "SayIt-x64-setup.exe";
const MAC_ARM_ALIAS_ASSET = "SayIt-arm64.dmg";
const LATEST_SCRIPT_TIMEOUT_MS = 6_000;
export const LEGACY_VERSION = "2.2.12";
const LEGACY_TAG = `v${LEGACY_VERSION}`;
const LEGACY_WINDOWS_ASSET = `SayIt_${LEGACY_VERSION}_x64-setup.exe`;
const LEGACY_MAC_ARM_ASSET = `SayIt_${LEGACY_VERSION}_arm64.dmg`;

export const REPO_LINKS = {
  authorHome: "https://henjicc.com/",
  bilibili: "https://space.bilibili.com/39337803",
  qqGroup: "https://qm.qq.com/q/NtUy2RvRyq",
  github: `https://github.com/${REPO}`,
  releases: `https://github.com/${REPO}/releases`,
  changelog: `https://github.com/${REPO}/blob/main/CHANGELOG.md`,
  plugins: `https://github.com/${REPO}/blob/main/.codex/skills/adapt-sayit-provider/references/plugin-api.md`,
} as const;

export const DOWNLOAD_LINKS: DownloadLinks = {
  windows: {
    primaryUrl: `${CNB_DOWNLOAD_PREFIX}latest/${WINDOWS_ALIAS_ASSET}`,
    githubUrl: `${GITHUB_LATEST_DOWNLOAD_PREFIX}${WINDOWS_ALIAS_ASSET}`,
  },
  macArm: {
    primaryUrl: `${CNB_DOWNLOAD_PREFIX}latest/${MAC_ARM_ALIAS_ASSET}`,
    githubUrl: `${GITHUB_LATEST_DOWNLOAD_PREFIX}${MAC_ARM_ALIAS_ASSET}`,
  },
};

export const LEGACY_DOWNLOAD_LINKS: DownloadLinks = {
  windows: {
    primaryUrl: `${CNB_DOWNLOAD_PREFIX}${LEGACY_TAG}/${LEGACY_WINDOWS_ASSET}`,
    githubUrl: `${GITHUB_DOWNLOAD_PREFIX}${LEGACY_TAG}/${LEGACY_WINDOWS_ASSET}`,
  },
  macArm: {
    primaryUrl: `${CNB_DOWNLOAD_PREFIX}${LEGACY_TAG}/${LEGACY_MAC_ARM_ASSET}`,
    githubUrl: `${GITHUB_DOWNLOAD_PREFIX}${LEGACY_TAG}/${LEGACY_MAC_ARM_ASSET}`,
  },
};

function normalizeVersion(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim().replace(/^v/i, "");
  return /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(trimmed) ? trimmed : null;
}

function safeUrlWithPrefix(url: unknown, prefixes: string | readonly string[]): string | null {
  if (typeof url !== "string") return null;
  const trimmed = url.trim();
  const list = typeof prefixes === "string" ? [prefixes] : prefixes;
  return list.some((prefix) => trimmed.startsWith(prefix)) ? trimmed : null;
}

function parseLatestReleasePayload(raw: unknown): LatestReleaseInfo | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as {
    version?: unknown;
    links?: {
      windows?: { primaryUrl?: unknown; githubUrl?: unknown };
      macArm?: { primaryUrl?: unknown; githubUrl?: unknown };
    };
  };
  const version = normalizeVersion(record.version);
  if (!version) return null;
  const githubPrefixes = [GITHUB_DOWNLOAD_PREFIX, GITHUB_LATEST_DOWNLOAD_PREFIX];
  const winPrimary = safeUrlWithPrefix(record.links?.windows?.primaryUrl, CNB_DOWNLOAD_PREFIX);
  const macPrimary = safeUrlWithPrefix(record.links?.macArm?.primaryUrl, CNB_DOWNLOAD_PREFIX);
  const winGithub = safeUrlWithPrefix(record.links?.windows?.githubUrl, githubPrefixes);
  const macGithub = safeUrlWithPrefix(record.links?.macArm?.githubUrl, githubPrefixes);
  if (!winPrimary && !macPrimary && !winGithub && !macGithub) {
    return null;
  }
  return {
    version,
    links: {
      windows: {
        primaryUrl: winPrimary ?? DOWNLOAD_LINKS.windows.primaryUrl,
        githubUrl: winGithub ?? DOWNLOAD_LINKS.windows.githubUrl,
      },
      macArm: {
        primaryUrl: macPrimary ?? DOWNLOAD_LINKS.macArm.primaryUrl,
        githubUrl: macGithub ?? DOWNLOAD_LINKS.macArm.githubUrl,
      },
    },
  };
}

declare global {
  interface Window {
    __sayitLatestRelease?: (payload: unknown) => void;
  }
}

/**
 * 通过 `<script>` 从 CNB 国内镜像读取最新正式版元数据，不访问 GitHub API、不受跨域 Origin 拦截。
 * 加载失败或超时时静默返回 null，页面继续使用 `DOWNLOAD_LINKS` 固定兜底链接。
 */
export function fetchLatestRelease(signal?: AbortSignal): Promise<LatestReleaseInfo | null> {
  if (typeof document === "undefined" || typeof window === "undefined" || signal?.aborted) {
    return Promise.resolve(null);
  }
  return new Promise((resolve) => {
    let settled = false;
    const script = document.createElement("script");
    const timer = window.setTimeout(() => finish(null), LATEST_SCRIPT_TIMEOUT_MS);

    const cleanup = () => {
      window.clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
      if (window.__sayitLatestRelease === onPayload) {
        delete window.__sayitLatestRelease;
      }
      script.onload = null;
      script.onerror = null;
      script.remove();
    };

    const finish = (result: LatestReleaseInfo | null) => {
      if (settled) return;
      settled = true;
      cleanup();
      resolve(result);
    };

    const onAbort = () => finish(null);
    const onPayload = (payload: unknown) => finish(parseLatestReleasePayload(payload));

    window.__sayitLatestRelease = onPayload;
    signal?.addEventListener("abort", onAbort, { once: true });

    script.async = true;
    script.referrerPolicy = "no-referrer";
    script.src = `${CNB_LATEST_SCRIPT_URL}?t=${Math.floor(Date.now() / 60_000)}`;
    script.onerror = () => finish(null);
    script.onload = () => finish(null);
    document.head.appendChild(script);
  });
}

export function detectPlatform(): "mac" | "win" {
  if (typeof navigator === "undefined") return "win";
  const ua = navigator.userAgent || "";
  if (/Mac/i.test(ua) && !/iPhone|iPad/i.test(ua)) return "mac";
  return "win";
}

export async function fetchStarCount(signal?: AbortSignal): Promise<number | null> {
  try {
    const res = await fetch(`https://api.github.com/repos/${REPO}`, { signal });
    if (!res.ok) return null;
    const count = ((await res.json()) as { stargazers_count?: unknown }).stargazers_count;
    return typeof count === "number" ? count : null;
  } catch {
    return null;
  }
}
