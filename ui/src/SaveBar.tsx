// The edit screens' sticky save bar (rework handoff 4.1 and 6): what
// changed, the rating it moves to, and Save (or Save and restart).
import { Button } from "@vector-im/compound-web";

import type { Level, Rating } from "./api";
import { LEVEL_WORD } from "./Trifecta";

export interface Chip {
  /** add: "+ Specs"; except: "− Except X"; removed: struck through. */
  kind: "add" | "except" | "removed";
  label: string;
}

const RANK: Record<Level, number> = { green: 0, amber: 1, red: 2 };

export function SaveBar({
  chips,
  before,
  after,
  live,
  profileName,
  version,
  busy,
  onSave,
  onDiscard,
}: {
  chips: Chip[];
  /** The saved rating, and the one the draft would have (null: rating). */
  before: Rating | null;
  after: Rating | null;
  live: boolean;
  profileName: string;
  version: number;
  busy: boolean;
  onSave: () => void;
  onDiscard: () => void;
}) {
  if (chips.length === 0) return null;
  const moved = before && after && before.level !== after.level;
  const red = after?.level === "red";
  const widens = live && before && after && RANK[after.level] > RANK[before.level];
  const blocked = red || widens || !after;
  return (
    <div className="gh-savebar" role="region" aria-label="Unsaved changes">
      <div className="gh-savebar-row">
        <span className="gh-savebar-count">
          {chips.length} unsaved {chips.length === 1 ? "change" : "changes"}:
        </span>
        <ul className="gh-chips">
          {chips.map((c, i) => (
            <li key={i} className={`gh-chip gh-chip--${c.kind}`}>
              <span aria-hidden="true">{c.kind === "add" ? "+" : c.kind === "except" ? "−" : "×"}</span>{" "}
              {c.kind === "removed" ? <s>{c.label}</s> : c.label}
              {c.kind === "removed" && <span className="gh-visually-hidden"> (removed)</span>}
            </li>
          ))}
        </ul>
        {moved && (
          <span className={`gh-savebar-rating gh-rating--${after!.level}`}>
            Rating: {LEVEL_WORD[before!.level]} → {LEVEL_WORD[after!.level]}
          </span>
        )}
        <span className="gh-spacer" />
        <button type="button" className="gh-link" onClick={onDiscard} disabled={busy}>
          Discard
        </button>
        <Button kind="primary" size="md" disabled={busy || blocked} onClick={onSave}>
          {widens ? "End the session to save this" : live ? "Save and restart" : "Save"}
        </Button>
      </div>
      {red && (
        <p className="gh-savebar-note gh-text-critical">
          This would be rated red, so it can't be saved. Remove one of the three parts first.
        </p>
      )}
      {!red && widens && (
        <p className="gh-savebar-note">
          This raises the rating while {profileName} is live. What Claude already read stays in open chats and would
          combine with the new access, so end the session first, then save.
        </p>
      )}
      {!red && !widens && live && (
        <p className="gh-savebar-note">
          {profileName} is live. Saving makes version {version + 1}: version {version} stops and version {version + 1}{" "}
          starts straight away. Whatever Claude already read in an open chat stays there.
        </p>
      )}
    </div>
  );
}

/** Rates a draft after it settles, so ticking quickly doesn't flood the core. */
export { useDraftRating } from "./useDraftRating";
