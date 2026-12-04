/** 品牌标记：图形取自 src-tauri/icons/source/icon-small.svg，默认底板跟随用户强调色，引导页支持单色反白。 */
export function AppMark({ size = "sm", tone = "accent" }: { size?: "sm" | "lg"; tone?: "accent" | "mono" }) {
  const large = size === "lg";
  const palette = tone === "mono"
    ? "bg-[var(--color-fg)] text-[var(--color-bg)]"
    : "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]";
  return (
    <span
      role="img"
      aria-label="说吧！"
      className={
        large
          ? `inline-flex h-10 w-10 flex-none items-center justify-center overflow-hidden rounded-[8px] ${palette}`
          : `block h-4 w-4 flex-none overflow-hidden rounded-[4px] ${palette}`
      }
    >
      <svg className={large ? "h-6 w-6" : "h-full w-full"} viewBox="0 0 1024 1024" fill="currentColor" aria-hidden>
        <path
          opacity="0.55"
          d="M189.8 416L189.8 416C209.7 416 224.5 434.3 220.4 453.8L192.9 583.2C189.8 597.7 177 608 162.2 608L162.2 608C142.3 608 127.5 589.7 131.6 570.2L159.1 440.8C162.2 426.3 175 416 189.8 416Z"
        />
        <path
          opacity="0.8"
          d="M337.2 384L337.2 384C367.1 384 389.4 411.5 383.2 440.7L348.7 602.8C344.1 624.5 324.9 640 302.8 640L302.8 640C272.9 640 250.6 612.5 256.8 583.3L291.3 421.2C295.9 399.5 315.1 384 337.2 384Z"
        />
        <path d="M597.2 320L667.1 320C732.1 320 764.5 320 787.1 333.4C807 345.1 821.9 363.6 829.2 385.4C837.6 410.3 830.9 442 817.4 505.5L801 582.3C791.8 625.7 787.2 647.4 775.7 663.6C765.5 677.9 751.7 689.1 735.6 696.1C717.3 704 695.2 704 650.8 704L580.9 704C515.9 704 483.5 704 460.9 690.6C441 678.9 426.1 660.4 418.8 638.6C410.4 613.7 417.1 582 430.6 518.5L447 441.7C456.2 398.3 460.8 376.6 472.3 360.4C482.5 346.1 496.3 334.9 512.4 327.9C530.7 320 552.8 320 597.2 320Z" />
      </svg>
    </span>
  );
}
