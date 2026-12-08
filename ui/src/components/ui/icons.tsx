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
