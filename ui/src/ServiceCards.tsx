// A profile page's service cards (rework handoff 2.3): what each service
// lets Claude do and reach. Display only; changes happen on the edit
// screens.
import { useEffect, useState } from "react";
import { Button } from "@vector-im/compound-web";
import LockIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock";

import {
  jiraProjectFlags,
  jiraProjects,
  type JiraFlags,
  type JiraProject,
  type Profile,
  type Rating,
  type Rule,
  type Status,
} from "./api";
import { driveSummary, ROOT_LABEL, rootOf, type Root } from "./profileText";
import { SERVICES } from "./services";
import { YesNo, PartChips, andList } from "./Trifecta";

/** Rules shown on a card before "and N more". */
const CARD_RULES = 5;

const KIND_WORD = { drive: "Drive", folder: "Folder", file: "File" } as const;

function CardHead({
  id,
  summary,
  rating,
  onEdit,
  frozen,
}: {
  id: "drive" | "jira";
  summary: string;
  rating: Rating | null;
  onEdit: () => void;
  frozen: boolean;
}) {
  const svc = SERVICES.find((s) => s.id === id)!;
  return (
    <>
      <div className="gh-scard-head">
        <span className="gh-scard-icon" aria-hidden="true">
          {svc.icon}
        </span>
        <div className="gh-scard-title">
          <h3 className="gh-scard-name">{svc.name}</h3>
          <span className="gh-scard-summary" title={summary}>
            {summary}
          </span>
        </div>
        {!frozen && (
          <Button kind="secondary" size="md" onClick={onEdit}>
            Edit access
          </Button>
        )}
      </div>
      <PartChips rating={rating} service={id} />
    </>
  );
}

function CanDo({ items, never }: { items: { label: string; yes: boolean; sub?: string }[]; never: string }) {
  return (
    <div className="gh-scard-section">
      <h4 className="gh-scard-label">Can do</h4>
      <div className="gh-cando">
        {items.map((i) => (
          <span key={i.label} className={i.yes ? "gh-cando-item" : "gh-cando-item gh-cando-item--no"}>
            <YesNo yes={i.yes} />
            <span>
              {i.label}
              <span className="gh-visually-hidden">{i.yes ? ": allowed" : ": not allowed"}</span>
              {i.sub && <span className="gh-secondary gh-small"> ({i.sub})</span>}
            </span>
          </span>
        ))}
      </div>
      <p className="gh-secondary gh-small">{never}</p>
    </div>
  );
}

/** "Product › Roadmap 2027" → ["Roadmap 2027", "Product"]. */
function split(r: Rule): [string, string] {
  const parts = r.display_path.split("›").map((s) => s.trim());
  const leaf = parts.pop() || r.display_path;
  return [leaf, parts.join(" › ")];
}

export function DriveCard({
  profile,
  rating,
  onEdit,
  frozen,
}: {
  profile: Profile;
  rating: Rating | null;
  onEdit: () => void;
  frozen: boolean;
}) {
  const d = profile.services.drive;
  // Exceptions sit under the include above them.
  const includes = d.rules
    .filter((r) => r.effect === "include")
    .sort((a, b) => a.display_path.localeCompare(b.display_path, "en-GB"));
  const exceptionsOf = (inc: Rule) =>
    d.rules.filter((r) => r.effect === "exclude" && r.ancestor_ids.includes(inc.target_id));
  const placed = new Set(includes.flatMap((i) => exceptionsOf(i).map((e) => e.id)));
  const orphans = d.rules.filter((r) => r.effect === "exclude" && !placed.has(r.id));
  const rows: { r: Rule; under: boolean }[] = [];
  for (const inc of includes) {
    rows.push({ r: inc, under: false });
    for (const e of exceptionsOf(inc)) rows.push({ r: e, under: true });
  }
  for (const o of orphans) rows.push({ r: o, under: false });
  const shown = rows.slice(0, CARD_RULES);
  const used = new Set(includes.map(rootOf));
  const empty = (Object.keys(ROOT_LABEL) as Root[]).filter((k) => !used.has(k)).map((k) => ROOT_LABEL[k]);

  return (
    <section className="gh-scard" aria-label="Google Drive">
      <CardHead id="drive" summary={driveSummary(d.rules)} rating={rating} onEdit={onEdit} frozen={frozen} />
      <CanDo
        items={[
          { label: "Read files", yes: true },
          {
            label: "Edit files",
            yes: d.access.edits,
            sub: d.access.edits ? (d.access.ask_before_edits ? "asks first" : "without asking") : undefined,
          },
        ]}
        never="Never: share, change permissions, move or delete."
      />
      <div className="gh-scard-section">
        <h4 className="gh-scard-label">Can reach</h4>
        <ul className="gh-reach">
          {shown.map(({ r, under }) => {
            const [leaf, path] = split(r);
            const include = r.effect === "include";
            return (
              <li key={r.id} className={under ? "gh-reach-row gh-reach-row--under" : "gh-reach-row"}>
                <span className={`gh-rule-sign gh-rule-sign--${r.effect}`} aria-label={include ? "Included" : "Except"}>
                  {include ? "+" : "−"}
                </span>
                <span className="gh-reach-text">
                  <span className="gh-reach-name">{include ? leaf : `Except ${leaf}`}</span>
                  {path && <span className="gh-secondary gh-small">{path}</span>}
                </span>
                <span className="gh-secondary gh-small">{include ? KIND_WORD[r.target_kind] : "Hidden"}</span>
              </li>
            );
          })}
        </ul>
        {rows.length > CARD_RULES && (
          <button type="button" className="gh-link" onClick={onEdit}>
            and {rows.length - CARD_RULES} more
          </button>
        )}
        {empty.length > 0 && (
          <p className="gh-reach-empty gh-secondary gh-small">
            <LockIcon width={16} height={16} aria-hidden="true" />
            Nothing from {andList(empty).replace(/ and /, " or ")}
          </p>
        )}
      </div>
    </section>
  );
}

export function JiraCard({
  profile,
  rating,
  status,
  onEdit,
  frozen,
}: {
  profile: Profile;
  rating: Rating | null;
  status: Status | null;
  onEdit: () => void;
  frozen: boolean;
}) {
  const j = profile.services.jira!;
  const signedIn = status?.jira.state === "signed_in";
  const [known, setKnown] = useState<Record<string, JiraProject>>({});
  const [flags, setFlags] = useState<Record<string, JiraFlags>>({});
  const ids = j.projects.map((p) => p.id).join(",");
  useEffect(() => {
    let live = true;
    jiraProjectFlags(j.site.cloud_id, ids.split(",")).then((f) => live && setFlags(f), () => {});
    if (signedIn)
      jiraProjects().then(
        (r) => live && setKnown(Object.fromEntries(r.projects.map((p) => [p.id, p]))),
        () => {},
      );
    return () => {
      live = false;
    };
  }, [j.site.cloud_id, ids, signedIn, rating]);

  const shown = j.projects.slice(0, CARD_RULES);
  const keysWith = (...w: ("comment" | "labels" | "create")[]) =>
    j.projects.filter((p) => w.some((k) => p[k])).map((p) => p.key);
  return (
    <section className="gh-scard" aria-label="Jira">
      <CardHead
        id="jira"
        summary={`${j.projects.length} ${j.projects.length === 1 ? "project" : "projects"}`}
        rating={rating}
        onEdit={onEdit}
        frozen={frozen}
      />
      <CanDo
        items={[
          { label: "Read issues and comments", yes: true },
          { label: "Comment", yes: keysWith("comment").length > 0, sub: keysWith("comment").join(", ") || undefined },
          ...(keysWith("labels").length
            ? [{ label: "Add labels", yes: true, sub: `${(j.access.labels ?? []).join(", ")} in ${keysWith("labels").join(", ")}` }]
            : []),
          { label: "Create issues", yes: keysWith("create").length > 0, sub: keysWith("create").join(", ") || undefined },
          ...(keysWith("comment", "create").length
            ? [{ label: "Asks before each new issue or comment", yes: j.access.ask }]
            : []),
        ]}
        never="Never: move or delete issues, remove labels, web links, watchers or attachments."
      />
      <div className="gh-scard-section">
        <h4 className="gh-scard-label">Can reach</h4>
        <ul className="gh-reach">
          {shown.map((ref) => {
            const p = known[ref.id];
            return (
              <li key={ref.id} className="gh-reach-row">
                <span className="gh-keypill">{p?.key ?? ref.key}</span>
                <span className="gh-reach-text">
                  <span className="gh-reach-name">{p?.name ?? ""}</span>
                </span>
                {flags[ref.id]?.outsiders && <span className="gh-tag gh-tag--critical">Outsiders write here</span>}
                {p?.issue_count != null && (
                  <span className="gh-secondary gh-small">{p.issue_count.toLocaleString("en-GB")}</span>
                )}
              </li>
            );
          })}
        </ul>
        {j.projects.length > CARD_RULES && (
          <button type="button" className="gh-link" onClick={onEdit}>
            and {j.projects.length - CARD_RULES} more
          </button>
        )}
        <p className="gh-secondary gh-small">
          On {j.site.url.replace(/^https?:\/\//, "")}
          {j.narrow_jql && (
            <>
              , narrowed to <span className="gh-mono">{j.narrow_jql}</span>
            </>
          )}
          {j.linked === "hide" && ". Linked issues elsewhere are hidden"}
        </p>
      </div>
    </section>
  );
}
