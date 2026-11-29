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
