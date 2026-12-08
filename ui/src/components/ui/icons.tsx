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
 * 本地模型面性双色图标（24×24 光学平衡）：
 * 顶面亮翠绿斜切 + 正面深翠绿实体机身 + 精工面板指示槽与状态圆点，
 * 与品牌面性图标保持同等视觉份量，并以翠绿色明确区分本机离线算力与云端服务商。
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
  const topFill = mono ? "currentColor" : theme === "dark" ? "#6EE7B7" : "#34D399";
  const bodyFill = mono ? "currentColor" : theme === "dark" ? "#10B981" : "#059669";
  const detailFill = mono ? "var(--color-bg)" : theme === "dark" ? "#ECFDF5" : "#FFFFFF";

  return (
    <svg viewBox="0 0 24 24" fill="none" className={className} aria-hidden>
      <path
        d="M7.2 4.2H16.8C17.95 4.2 18.95 4.94 19.27 6.04L21.5 13.8H2.5L4.73 6.04C5.05 4.94 6.05 4.2 7.2 4.2Z"
        fill={topFill}
        fillOpacity={mono ? 0.55 : 1}
      />
      <rect x="2.5" y="11.2" width="19" height="8.8" rx="2.6" fill={bodyFill} />
      <rect x="5.5" y="14.6" width="5.8" height="2" rx="1" fill={detailFill} fillOpacity={mono ? 1 : 0.92} />
      <circle cx="17.2" cy="15.6" r="1.35" fill={detailFill} />
    </svg>
  );
}
