// The lethal trifecta (rework handoff 3): the panel on a profile page, and
// the rating pill used in lists. The core rates; this only draws.
import type { Level, Rating, Reason } from "./api";

export const LEVEL_WORD: Record<Level, string> = { green: "Green", amber: "Amber", red: "Red" };

/** "a, b and c". */
export function andList(items: string[]): string {
  if (items.length <= 1) return items.join("");
  return `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;
}

type PartKey = "private_data" | "untrusted_content" | "external_communication";

const PARTS: { key: PartKey; name: string; absent: string }[] = [
  { key: "private_data", name: "Private data", absent: "nothing included" },
  { key: "untrusted_content", name: "Untrusted content", absent: "colleagues only" },
  { key: "external_communication", name: "External communication", absent: "read-only" },
];

/** The parts a service contributes, for its card's tags. */
export function partsFrom(rating: Rating | null, service: string): string[] {
  if (!rating) return [];
  return PARTS.filter((p) => rating[p.key].some((r: Reason) => r.service === service)).map((p) => p.name);
}

export function RatingPill({ level, parts }: { level: Level; parts?: number }) {
  return (
    <span className={`gh-rating gh-rating--${level}`}>
      {LEVEL_WORD[level]}
      {parts !== undefined && <span className="gh-rating-count"> {parts} of 3</span>}
    </span>
  );
}

const TICK = (
  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="3" aria-hidden="true">
    <path d="m5 12.5 4.5 4.5L19 7.5" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);
const CROSS = (
  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" aria-hidden="true">
    <path d="M6 6l12 12M18 6 6 18" strokeLinecap="round" />
  </svg>
);

/** A tick in a filled circle, or a cross in a dashed one. */
export function YesNo({ yes, tone = "success" }: { yes: boolean; tone?: string }) {
  return (
    <span className={yes ? `gh-yesno gh-yesno--yes gh-yesno--${tone}` : "gh-yesno gh-yesno--no"}>
      {yes ? TICK : CROSS}
    </span>
  );
}

export function TrifectaPanel({ rating }: { rating: Rating | null }) {
  const level = rating?.level ?? "green";
  return (
    <section
      className={`gh-trifecta gh-trifecta--${level}`}
      aria-labelledby="trifecta-h"
      aria-describedby="trifecta-caveat"
    >
      <div className="gh-trifecta-top">
        <h2 id="trifecta-h" className="gh-trifecta-label">
          Lethal trifecta
        </h2>
        <p id="trifecta-caveat" className="gh-trifecta-caveat">
          Counts only what Gatehouse grants. Claude's other tools in the same chat, such as web search, can add the
          rest.
        </p>
        {rating ? <RatingPill level={rating.level} parts={rating.parts} /> : <span className="gh-secondary">…</span>}
      </div>
      <ul className="gh-trifecta-parts">
        {PARTS.map((p) => {
          const reasons = rating?.[p.key] ?? [];
          const yes = reasons.length > 0;
          const why = yes ? andList(reasons.map((r) => r.text)) : p.absent;
          return (
            <li key={p.key} className={yes ? "gh-part gh-part--yes" : "gh-part"} title={`${p.name} · ${why}`}>
              <YesNo yes={yes} tone={level} />
              <span className="gh-part-text">
                <span className="gh-part-name">{p.name}</span>
                <span className="gh-visually-hidden">{yes ? ": yes" : ": no"}</span>
                <span className="gh-part-why"> · {why}</span>
              </span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
