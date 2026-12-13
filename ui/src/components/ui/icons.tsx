import { useId } from "react";
import { X } from "lucide-react";

export function ClearIcon() {
  return <X className="h-4 w-4" strokeWidth={1.8} aria-hidden />;
}

/** 真实悬浮球造型图标：外圆环内嵌麦克风。 */
export function FloatingOrbIcon({ className, strokeWidth = 1.75 }: { className?: string; strokeWidth?: number }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      aria-hidden
    >
      <circle cx="12" cy="12" r="10" />
      <rect x="9.5" y="6.5" width="5" height="7.5" rx="2.5" />
      <path d="M7.5 11.5a4.5 4.5 0 0 0 9 0" />
      <path d="M12 16v2.2" />
    </svg>
  );
}

/** 字幕轨图标：画框底部双行字幕条。 */
export function SubtitleTrackIcon({ className, strokeWidth = 1.75 }: { className?: string; strokeWidth?: number }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      aria-hidden
    >
      <rect x="3" y="4.5" width="18" height="15" rx="2.5" />
      <path d="M7 13h5" />
      <path d="M15 13h2" />
      <path d="M7 16.2h2.5" />
      <path d="M12.5 16.2H17" />
    </svg>
  );
}

/** 扩展插件线性图标：三枚对齐圆角模块 + 右上角 45° 嵌合块，与侧栏几何线性图标保持一致的视觉份量。 */
export function PluginIcon({ className, strokeWidth = 1.6 }: { className?: string; strokeWidth?: number }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      aria-hidden
    >
      <rect x="3.2" y="3.2" width="7" height="7" rx="1.6" />
      <rect x="3.2" y="13.8" width="7" height="7" rx="1.6" />
      <rect x="13.8" y="13.8" width="7" height="7" rx="1.6" />
      <rect x="14.5" y="3.7" width="5.8" height="5.8" rx="1.4" transform="rotate(45 17.4 6.6)" />
    </svg>
  );
}

/**
 * 本地模型面性双层图标（24×24 光学平衡）：
 * 双层墨岩灰圆角算力舱 + 翡翠绿运行指示灯，与云端品牌面性图标保持同等视觉份量，
 * 并自动适配亮/暗纯灰阶背景。
 */
export function LocalModelIcon({
  theme = "light",
  variant = "color",
  className,
}: {
  theme?: "light" | "dark";
  variant?: "color" | "mono";
  className?: string;
}) {
  const mono = variant === "mono";
  const topFill = mono ? "currentColor" : theme === "dark" ? "#71717A" : "#334155";
  const bottomFill = mono ? "currentColor" : theme === "dark" ? "#52525B" : "#1E293B";
  const slotFill = mono ? "var(--color-bg)" : theme === "dark" ? "#27272A" : "#64748B";
  const ledFill = mono ? "var(--color-bg)" : theme === "dark" ? "#34D399" : "#10B981";

  return (
    <svg viewBox="0 0 24 24" fill="none" className={className} aria-hidden>
      <rect x="2.5" y="4" width="19" height="7" rx="2.3" fill={topFill} fillOpacity={mono ? 0.72 : 1} />
      <rect x="5.4" y="6.6" width="5.2" height="1.8" rx="0.9" fill={slotFill} />
      <circle cx="17.5" cy="7.5" r="1.35" fill={ledFill} />
      <rect x="2.5" y="13" width="19" height="7" rx="2.3" fill={bottomFill} />
      <rect x="5.4" y="15.6" width="5.2" height="1.8" rx="0.9" fill={slotFill} />
      <circle cx="17.5" cy="16.5" r="1.35" fill={ledFill} />
    </svg>
  );
}

/**
 * 天翼 AI · 星辰 MaaS 品牌矢量图标（24×24 光学平衡）：
 * 按官方星辰徽标几何曲线重绘，支持亮/暗背景色阶适配与单色变体，
 * 并通过唯一前缀隔离 `<defs>` 渐变 ID，避免同页多实例冲突。
 */
export function TeleAiIcon({
  theme = "light",
  variant = "color",
  idPrefix,
  className,
}: {
  theme?: "light" | "dark";
  variant?: "color" | "mono";
  idPrefix?: string;
  className?: string;
}) {
  const rawId = useId();
  const prefix = idPrefix ?? `teleai_${rawId.replace(/[^a-zA-Z0-9_-]/g, "")}`;
  const mono = variant === "mono";
  const dark = theme === "dark";

  const stemId = `${prefix}_stem`;
  const wingId = `${prefix}_wing`;
  const starId = `${prefix}_star`;
  const foldId = `${prefix}_fold`;

  return (
    <svg viewBox="0 0 24 24" fill="none" className={className} aria-hidden>
      {!mono && (
        <defs>
          <linearGradient id={stemId} x1="3.5" y1="2.2" x2="8.5" y2="21.8" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor={dark ? "#4F8FFF" : "#387CF5"} />
            <stop offset="52%" stopColor={dark ? "#3164F0" : "#2350DA"} />
            <stop offset="100%" stopColor={dark ? "#203FD4" : "#142ABE"} />
          </linearGradient>
          <linearGradient id={wingId} x1="8.4" y1="7.4" x2="21.8" y2="4.2" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor={dark ? "#1B35CE" : "#1122B8"} />
            <stop offset="55%" stopColor={dark ? "#3061EC" : "#224ED6"} />
            <stop offset="100%" stopColor={dark ? "#5496FF" : "#3A80F7"} />
          </linearGradient>
          <linearGradient id={starId} x1="11.2" y1="19.6" x2="20.6" y2="10.8" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor={dark ? "#3EA0FF" : "#2788FF"} />
            <stop offset="48%" stopColor={dark ? "#5856F5" : "#4042E2"} />
            <stop offset="100%" stopColor={dark ? "#E466FF" : "#CC4DF2"} />
          </linearGradient>
          <linearGradient id={foldId} x1="15.2" y1="19.2" x2="21.0" y2="20.6" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor={dark ? "#549DFF" : "#3983FA"} />
            <stop offset="100%" stopColor={dark ? "#2A4FE0" : "#1836C6"} />
          </linearGradient>
        </defs>
      )}
      <path
        d="M14.34 2.19C11.07 2.19 8.43 4.78 8.43 7.99C8.43 8.69 8.55 9.37 8.79 9.99C8.75 9.89 8.73 9.79 8.73 9.68C8.73 9.19 9.14 8.79 9.64 8.79C9.76 8.79 9.88 8.82 9.98 8.86C11.83 9.7 13.82 10.12 15.82 10.12C17.54 10.12 19.09 9.55 20.21 8.62C21.31 7.71 22 6.44 22 5.05C22 3.47 20.69 2.19 19.08 2.19H14.34Z"
        fill={mono ? "currentColor" : `url(#${wingId})`}
        fillOpacity={mono ? 0.78 : undefined}
      />
      <path
        d="M2.9 2.19C2.4 2.19 2 2.58 2 3.07V18.95C2 20.53 3.31 21.81 4.92 21.81C6.35 21.81 7.64 21.13 8.57 20.04C9.51 18.94 10.09 17.42 10.09 15.75C10.09 13.98 9.74 12.2 9.03 10.54C8.97 10.38 8.89 10.22 8.82 10.06C8.81 10.04 8.8 10.02 8.79 10C8.56 9.37 8.43 8.69 8.43 7.98C8.43 4.78 11.07 2.19 14.34 2.19H2.9Z"
        fill={mono ? "currentColor" : `url(#${stemId})`}
      />
      <path
        d="M10.59 10.84C12.41 13.44 12.65 16.75 11.27 19.52C11.08 19.9 10.86 20.28 10.61 20.63C10.51 20.77 10.69 20.95 10.83 20.85C11.65 20.3 12.54 19.9 13.46 19.65C13.91 19.53 14.36 19.45 14.82 19.4C17.1 18.73 18.89 16.95 19.56 14.71C19.61 14.28 19.69 13.87 19.8 13.45C20.05 12.54 20.45 11.66 21.01 10.86C21.11 10.72 20.94 10.55 20.79 10.64C20.43 10.88 20.05 11.1 19.67 11.28C16.85 12.61 13.47 12.39 10.81 10.62C10.78 10.6 10.75 10.59 10.72 10.59C10.61 10.59 10.51 10.73 10.59 10.84Z"
        fill={mono ? "currentColor" : `url(#${starId})`}
        fillOpacity={mono ? 0.9 : undefined}
      />
      <path
        d="M14.81 19.4C16.88 19.17 19.02 19.66 20.82 20.88C20.96 20.97 21.14 20.8 21.04 20.66C19.81 18.87 19.31 16.76 19.55 14.71C18.89 16.96 17.1 18.73 14.81 19.4Z"
        fill={mono ? "currentColor" : `url(#${foldId})`}
        fillOpacity={mono ? 0.65 : undefined}
      />
    </svg>
  );
}
