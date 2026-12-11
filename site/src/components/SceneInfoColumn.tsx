export function SceneInfoColumn({
  eyebrow,
  title,
  subtitle,
  points,
}: {
  eyebrow: string;
  title: string;
  subtitle: string;
  points: readonly string[];
}) {
  return (
    <div className="stagger-1 flex flex-col items-start text-left">
      <span
        className="text-xs font-semibold tracking-wider uppercase"
        style={{ color: "var(--si-accent-text)" }}
      >
        {eyebrow}
      </span>

      <h2
        className="mt-3 text-3xl font-semibold tracking-tight sm:text-5xl"
        style={{ color: "var(--si-fg)", lineHeight: 1.14 }}
      >
        {title}
      </h2>

      <p
        className="mt-4 text-base leading-relaxed sm:text-lg"
        style={{ color: "var(--si-fg-muted)" }}
      >
        {subtitle}
      </p>

      <ul className="mt-8 space-y-3.5">
        {points.map((point) => (
          <li
            key={point}
            className="flex items-center gap-3 text-sm sm:text-[15px]"
            style={{ color: "var(--si-fg-subtle)" }}
          >
            <span
              className="h-1.5 w-1.5 flex-none rounded-full"
              style={{ background: "var(--si-accent)" }}
              aria-hidden="true"
            />
            <span>{point}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
