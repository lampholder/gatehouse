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

const PARTS: { key: PartKey; name: string; absent: string; short?: string }[] = [
  { key: "private_data", name: "Private data", absent: "nothing included" },
  { key: "untrusted_content", name: "Untrusted content", absent: "colleagues only" },
  {
    key: "external_communication",
    name: "External communication",
    absent: "read-only",
    // So three chips fit on one line of a service card.
    short: "External comms",
  },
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

/** A service's three parts as chips (rework handoff 2.3): filled with a
 * tick in the profile's rating colour where it contributes, dashed with a
 * cross where it doesn't. Always all three, in the panel's order. */
export function PartChips({ rating, service }: { rating: Rating | null; service: string }) {
  const level = rating?.level ?? "green";
  const has = new Set(partsFrom(rating, service));
  return (
    <ul className="gh-partchips" aria-label="Lethal trifecta parts">
      {PARTS.map((p) => {
        const yes = has.has(p.name);
        return (
          <li
            key={p.key}
            className={yes ? `gh-partchip gh-partchip--${level}` : "gh-partchip gh-partchip--no"}
            title={p.name}
          >
            {yes ? TICK : CROSS}
            {p.short ? (
              <>
                <span aria-hidden="true">{p.short}</span>
                <span className="gh-visually-hidden">{p.name}</span>
              </>
            ) : (
              p.name
            )}
            <span className="gh-visually-hidden">{yes ? ": yes" : ": no"}</span>
          </li>
        );
      })}
    </ul>
  );
}

/** The panel (rework handoff 3): the rating word is the headline, in a fixed
 * column; the parts and their reasons explain it. */
export function TrifectaPanel({ rating }: { rating: Rating | null }) {
  const level = rating?.level ?? "green";
  return (
    <section className="gh-trifecta-section" aria-labelledby="trifecta-h">
      <div className="gh-trifecta-title">
        <h2 id="trifecta-h" className="gh-h2">
          Lethal trifecta
        </h2>
        <p id="trifecta-caveat" className="gh-secondary">
          Counts only what Gatehouse grants. Other tools in the same chat, like web search, can add the rest.
        </p>
      </div>
      <div
        className={`gh-trifecta gh-trifecta--${rating ? level : "pending"}`}
        aria-describedby="trifecta-caveat"
        aria-busy={!rating}
      >
        <div className="gh-trifecta-word">{rating ? LEVEL_WORD[rating.level] : "…"}</div>
        <ul className="gh-trifecta-parts">
          {PARTS.map((p) => {
            const reasons = rating?.[p.key] ?? [];
            const yes = reasons.length > 0;
            const why = yes ? andList(reasons.map((r) => r.text)) : p.absent;
            return (
              // The reason is on hover only; the service cards' chips show
              // where each part comes from (rework follow-ups 1).
              <li key={p.key} className={yes ? "gh-part gh-part--yes" : "gh-part"} title={why}>
                <span className={yes ? "gh-part-dot gh-part-dot--yes" : "gh-part-dot"} aria-hidden="true" />
                <span className="gh-part-text">
                  <span className="gh-part-name">{p.name}</span>
                  <span className="gh-visually-hidden">
                    {yes ? ": yes, " : ": no, "}
                    {why}
                  </span>
                </span>
              </li>
            );
          })}
        </ul>
      </div>
    </section>
  );
}
