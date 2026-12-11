export function SceneRail({
  labels,
  current,
  onSelect,
}: {
  labels: readonly string[];
  current: number;
  onSelect: (index: number) => void;
}) {
  return (
    <>
      <nav
        className="fixed right-4 top-1/2 z-40 hidden -translate-y-1/2 flex-col items-end gap-2 sm:flex"
        aria-label="Scene navigation"
      >
        {labels.map((label, index) => (
          <button
            key={label}
            type="button"
            className="rail-btn"
            aria-current={index === current ? "true" : undefined}
            aria-label={label}
            onClick={() => onSelect(index)}
          >
            <span className="rail-label">{label}</span>
            <span className="rail-dot block" />
          </button>
        ))}
      </nav>

      <div
        className="si-mono pointer-events-none fixed bottom-5 left-6 z-40 hidden text-xs sm:block"
        style={{ color: "var(--si-fg-faint)" }}
      >
        <span>{String(current + 1).padStart(2, "0")}</span> / {String(labels.length).padStart(2, "0")}
      </div>
    </>
  );
}
