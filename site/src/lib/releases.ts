export interface PlatformAsset {
  primaryUrl: string;
  githubUrl: string;
}

export interface ReleaseInfo {
  version: string;
  tag: string;
  windows: PlatformAsset;
  macArm: PlatformAsset;
  macIntel: PlatformAsset;
}

const DEFAULT_VERSION = "2.0.0";
const REPO = "henjicc/say-it";
const ALLOWED_HOSTS = new Set(["cnb.cool", "github.com"]);

const MANIFEST_URLS = [
  `https://cnb.cool/${REPO}/-/releases/download/update-manifest/update.json`,
  `https://github.com/${REPO}/releases/download/update-manifest/update.json`,
] as const;

export const REPO_LINKS = {
  github: `https://github.com/${REPO}`,
  releases: `https://github.com/${REPO}/releases`,
  changelog: `https://github.com/${REPO}/blob/main/CHANGELOG.md`,
  plugins: `https://github.com/${REPO}/blob/main/.codex/skills/adapt-sayit-provider/references/plugin-api.md`,
} as const;

function buildFallbackAsset(tag: string, filename: string): PlatformAsset {
  const encodedTag = encodeURIComponent(tag);
  const encodedFile = encodeURIComponent(filename);
  return {
    primaryUrl: `https://cnb.cool/${REPO}/-/releases/download/${encodedTag}/${encodedFile}`,
    githubUrl: `https://github.com/${REPO}/releases/download/${encodedTag}/${encodedFile}`,
  };
}

export function fallbackReleaseInfo(version = DEFAULT_VERSION): ReleaseInfo {
  const tag = `v${version}`;
  return {
    version,
    tag,
    windows: buildFallbackAsset(tag, `SayIt_${version}_x64-setup.exe`),
    macArm: buildFallbackAsset(tag, `SayIt_${version}_arm64.dmg`),
    macIntel: buildFallbackAsset(tag, `SayIt_${version}_x64.dmg`),
  };
}

function safeDownloadUrl(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== "https:") return null;
    if (!ALLOWED_HOSTS.has(parsed.hostname.toLowerCase())) return null;
    return parsed.toString();
  } catch {
    return null;
  }
}

function pickAsset(
  platforms: Record<string, { urls?: unknown[] } | undefined> | undefined,
  key: string,
  fallback: PlatformAsset,
): PlatformAsset {
  const urls = (platforms?.[key]?.urls ?? [])
    .map(safeDownloadUrl)
    .filter((item): item is string => Boolean(item));
  if (urls.length === 0) return fallback;
  const cnb = urls.find((u) => new URL(u).hostname.toLowerCase() === "cnb.cool");
  const gh = urls.find((u) => new URL(u).hostname.toLowerCase() === "github.com");
  return {
    primaryUrl: cnb ?? urls[0],
    githubUrl: gh ?? urls[urls.length - 1] ?? fallback.githubUrl,
  };
}

export async function fetchLatestRelease(signal?: AbortSignal): Promise<ReleaseInfo> {
  const base = fallbackReleaseInfo();
  for (const url of MANIFEST_URLS) {
    try {
      const response = await fetch(url, { signal, cache: "no-store" });
      if (!response.ok) continue;
      const envelope = (await response.json()) as { payload?: unknown };
      if (typeof envelope?.payload !== "string") continue;
      const payload = JSON.parse(envelope.payload) as {
        channels?: {
          stable?: {
            version?: string;
            tag?: string;
            platforms?: Record<string, { urls?: unknown[] }>;
          };
        };
      };
      const stable = payload?.channels?.stable;
      if (!stable?.version) continue;
      const fallback = fallbackReleaseInfo(stable.version);
      return {
        version: stable.version,
        tag: stable.tag || fallback.tag,
        windows: pickAsset(stable.platforms, "windows-x86_64", fallback.windows),
        macArm: pickAsset(stable.platforms, "macos-aarch64", fallback.macArm),
        macIntel: pickAsset(stable.platforms, "macos-x86_64", fallback.macIntel),
      };
    } catch {
      // 网络受限或首次发版前尚无清单时，静默尝试下一源并回落到内置版本直链
    }
  }
  return base;
}

export function detectPlatform(): "mac" | "win" {
  if (typeof navigator === "undefined") return "win";
  const ua = navigator.userAgent || "";
  if (/Mac/i.test(ua) && !/iPhone|iPad/i.test(ua)) return "mac";
  return "win";
}
