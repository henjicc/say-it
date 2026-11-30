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

/** 文稿对齐图标：文稿行与时间轴波形对齐。 */
export function ScriptAlignIcon({ className, strokeWidth = 1.75 }: { className?: string; strokeWidth?: number }) {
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
      <path d="M4 6.5h9" />
      <path d="M4 11.5h7" />
      <path d="M4 16.5h9" />
      <path d="M17 8v8" />
      <path d="M20 10.2v3.6" />
      <path d="M14 10.2v3.6" />
    </svg>
  );
}

/** 智能断句与排版图标：整齐文本行加微光星芒。 */
export function FormatSparkIcon({ className, strokeWidth = 1.75 }: { className?: string; strokeWidth?: number }) {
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
      <path d="M4 7h10" />
      <path d="M4 12h7" />
      <path d="M4 17h12" />
      <path d="M18.5 4.5l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8.8-2.2Z" />
    </svg>
  );
}
