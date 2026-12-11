export function AnimatedChars({
  text,
  startPct,
  endPct,
  loopSec = 8,
}: {
  text: string;
  startPct: number;
  endPct: number;
  loopSec?: number;
}) {
  const chars = Array.from(text);
  const step = chars.length > 1 ? (endPct - startPct) / (chars.length - 1) : 0;
  return (
    <>
      {chars.map((char, index) => {
        const delay = (((startPct + index * step) / 100) * loopSec).toFixed(2);
        return (
          <span key={index} className="fd-ch" style={{ animationDelay: `${delay}s` }}>
            {char}
          </span>
        );
      })}
    </>
  );
}
