const R = 5;
const LINE = 2;
const ROUND = 2 * Math.PI * R;
/** The longest line that still leaves a gap between its round ends, so a
 *  nearly full ring isn't read as 100%. */
const LONGEST = ROUND - LINE - 1;

/** A small ring that fills clockwise from the top. The number beside it says
 *  the same, so it's hidden from screen readers. */
export function UsageRing({ pct }: { pct: number }) {
  const length = pct >= 100 ? ROUND : Math.min(LONGEST, (pct / 100) * ROUND);
  return (
    <svg className="usage-ring ex-icon" viewBox="0 0 12 12" aria-hidden="true">
      <circle className="track" cx="6" cy="6" r={R} />
      {pct > 0 && (
        <circle
          cx="6"
          cy="6"
          r={R}
          strokeLinecap="round"
          strokeDasharray={`${length} ${ROUND}`}
          transform="rotate(-90 6 6)"
        />
      )}
    </svg>
  );
}
