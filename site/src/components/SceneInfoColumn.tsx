import type { BulletItem } from "@site/i18n/messages";

export function SceneInfoColumn({
  eyebrow,
  title,
  subtitle,
  points,
}: {
  eyebrow: string;
  title: string;
  subtitle: string;
  points: readonly BulletItem[];
}) {
  return (
    <div className="stagger-1 flex flex-col items-start text-left">
      <span
        className="mb-3 inline-flex items-center gap-2 rounded-[6px] border px-2.5 py-1 text-xs font-medium"
        style={{
          background: "var(--si-surface)",
          borderColor: "var(--si-line)",
          color: "var(--si-accent-text)",
        }}
      >
        <span
          className="h-1.5 w-1.5 rounded-full"
          style={{ background: "var(--si-accent)" }}
          aria-hidden="true"
        />
        {eyebrow}
      </span>

      <h2
        className="text-2xl font-semibold tracking-tight sm:text-4xl"
        style={{ color: "var(--si-fg)", lineHeight: 1.16 }}
      >
        {title}
      </h2>

      <p
        className="mt-3 text-sm leading-relaxed"
        style={{ color: "var(--si-fg-muted)" }}
      >
        {subtitle}
      </p>

      <ul className="mt-6 w-full space-y-3 border-t pt-5" style={{ borderColor: "var(--si-line)" }}>
        {points.map((item) => (
          <li key={item.title} className="flex items-start gap-2.5 text-left">
            <span
              className="mt-1.5 h-1.5 w-1.5 flex-none rounded-full"
              style={{ background: "var(--si-accent)" }}
              aria-hidden="true"
            />
            <div className="min-w-0">
              <div className="text-xs font-semibold sm:text-sm" style={{ color: "var(--si-fg)" }}>
                {item.title}
              </div>
              <div className="mt-0.5 text-xs leading-relaxed" style={{ color: "var(--si-fg-subtle)" }}>
                {item.desc}
              </div>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}
