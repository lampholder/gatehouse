// The profile editor's Drive tree (spec 9.2). Rows load lazily on expand.
// Each row's checkbox state comes from the core's policy module
// (`editor_rows`); a click goes to `editor_toggle`. This file only draws.
import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Button } from "@vector-im/compound-web";
import ChevronDownIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-down";
import ChevronRightIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-right";
import LockIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock";
import CheckIcon from "@vector-im/compound-design-tokens/assets/web/icons/check";
import CloseIcon from "@vector-im/compound-design-tokens/assets/web/icons/close";
import RestartIcon from "@vector-im/compound-design-tokens/assets/web/icons/restart";

import {
  browse,
  editorRows,
  type BrowseItem,
  type Check,
  type EditorNode,
  type Listing,
  type RowStatus,
  type RowView,
  type Rule,
  type TargetKind,
} from "./api";
import { rootOf } from "./profileText";

type Tab = "shared_drives" | "my_drive" | "shared_with_me";

const TABS: { tab: Tab; label: string }[] = [
  { tab: "shared_drives", label: "Shared drives" },
  { tab: "my_drive", label: "My Drive" },
  { tab: "shared_with_me", label: "Shared with me" },
];

interface Node {
  items: BrowseItem[];
  next: string | null;
  loading: boolean;
  error: string | null;
}

const EMPTY: Node = { items: [], next: null, loading: false, error: null };

/** Cache key for one listing. */
const keyOf = (l: Listing): string => (l.kind === "folder" ? `folder:${l.folder_id}` : l.kind);

function childListing(item: BrowseItem): Listing | null {
  return item.children_of ? { kind: "folder", folder_id: item.children_of, drive_id: item.drive_id } : null;
}

// Icons as in docs/design/source/Main.dc.html.
const svg = (children: ReactNode) => (
  <svg
    width="20"
    height="20"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.8"
    strokeLinecap="round"
    strokeLinejoin="round"
  >
    {children}
  </svg>
);
const DRIVE_ICON = svg(
  <>
    <rect x="3" y="13" width="18" height="7" rx="2" />
    <path d="M5 13 7.5 5h9l2.5 8" />
    <path d="M7 16.5h.01M10.5 16.5h.01" />
  </>,
);
const FOLDER_ICON = svg(<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />);
const DOC_ICON = svg(
  <>
    <path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z" />
    <path d="M14 3v5h5M9 13h6M9 17h6" />
  </>,
);
const SHEET_ICON = svg(
  <>
    <rect x="4" y="3" width="16" height="18" rx="2" />
    <path d="M4 9h16M4 15h16M10 3v18" />
  </>,
);
const SLIDES_ICON = svg(
  <>
    <rect x="3" y="5" width="18" height="14" rx="2" />
    <path d="M7 9h10M7 13h6" />
  </>,
);

function baseIcon(item: BrowseItem) {
  if (item.kind === "drive") return DRIVE_ICON;
  if (item.kind === "folder" || item.children_of) return FOLDER_ICON;
  if (item.mime_type === "application/vnd.google-apps.spreadsheet") return SHEET_ICON;
  if (item.mime_type === "application/vnd.google-apps.presentation") return SLIDES_ICON;
  return DOC_ICON;
}

/** A curved arrow on the icon's corner, as Drive marks shortcuts. */
const SHORTCUT_BADGE = (
  <svg className="gh-shortcut-badge" width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
    <circle cx="6" cy="6" r="6" />
    <path d="M3.5 8.5V7a2.5 2.5 0 0 1 2.5-2.5h2.5M7 3l1.5 1.5L7 6" />
  </svg>
);

function iconFor(item: BrowseItem) {
  const base = baseIcon(item);
  if (item.kind !== "shortcut") return base;
  return (
    <>
      {base}
      {SHORTCUT_BADGE}
    </>
  );
}

/**
 * A shortcut's tick follows where its target really is, not the folder the
 * shortcut sits in, so ticking that folder doesn't tick it.
 */
function shortcutNote(item: BrowseItem): string | undefined {
  if (item.kind !== "shortcut") return undefined;
  const what = item.children_of ? "a folder" : "a file";
  return `Shortcut to ${what} that lives somewhere else. Ticking the folder it's in doesn't include it; tick the shortcut itself, or the place it points to.`;
}

const DAY = 24 * 60 * 60 * 1000;

function edited(iso: string | null): string {
  if (!iso) return "";
  const then = new Date(iso);
  const days = Math.floor((startOfDay(new Date()) - startOfDay(then)) / DAY);
  if (days <= 0) return "Edited today";
  if (days === 1) return "Edited yesterday";
  if (days < 7) return `Edited ${days} days ago`;
  if (days < 14) return "Edited last week";
  if (days < 35) return `Edited ${Math.floor(days / 7)} weeks ago`;
  return `Edited ${then.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" })}`;
}

function startOfDay(d: Date): number {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

function meta(item: BrowseItem): string {
  if (item.kind === "drive") return "Shared drive";
  if (item.kind === "shortcut") return item.children_of ? "Shortcut to a folder" : "Shortcut to a file";
  return edited(item.modified_time);
}

/** Where a row sits, for the rule it would make. */
interface Ctx {
  ancestors: string[];
  names: string[];
  /** Below a shortcut: the names are where the shortcut is. */
  via: boolean;
}

const ROOT_NAMES: Record<Tab, string[]> = {
  shared_drives: [],
  my_drive: ["My Drive"],
  shared_with_me: ["Shared with me"],
};

/**
 * The editor's view of a row: the id a rule would target (a shortcut's
 * target), its kind and where it sits. Below a shortcut the chain starts
 * again at the target, because that's where Drive will place its contents
 * when deciding access. `null` for a shortcut whose target is unknown.
 */
function editorNode(item: BrowseItem, ctx: Ctx): EditorNode | null {
  const display_path = [...ctx.names, item.name || "Untitled"].join(" › ");
  if (item.kind === "shortcut") {
    if (!item.target_id) return null;
    const kind: TargetKind = item.children_of ? "folder" : "file";
    return { id: item.target_id, kind, ancestor_ids: [], display_path, drive_id: null, via_shortcut: true };
  }
  return {
    id: item.id,
    kind: item.kind,
    ancestor_ids: ctx.ancestors,
    display_path,
    drive_id: item.drive_id,
    via_shortcut: ctx.via,
  };
}

const STATUS_TEXT: Record<RowStatus, string> = {
  included: "Included",
  included_with_exceptions: "Included, with exceptions",
  inherited: "Inherited",
  excluded: "Excluded",
  excluded_with_exceptions: "Excluded, with exceptions",
  excluded_with_parent: "Excluded with parent",
  partly: "Partly",
  off: "",
};

const ARIA: Record<Check, "true" | "false" | "mixed"> = {
  included: "true",
  inherited: "true",
  excluded: "false",
  excluded_with_parent: "false",
  partly: "mixed",
  off: "false",
};

function Glyph({ check }: { check: Check }) {
  switch (check) {
    case "included":
    case "inherited":
      return <CheckIcon width={14} height={14} />;
    case "excluded":
    case "excluded_with_parent":
      return <CloseIcon width={14} height={14} />;
    case "partly":
      return <span className="gh-check-dash" />;
    case "off":
      return null;
  }
}

export function DriveTree({
  rules,
  onToggle,
  busy,
  changed,
}: {
  rules: Rule[];
  onToggle: (node: EditorNode) => void;
  busy: boolean;
  /** Target ids whose rule changed since the last save: tagged "Changed". */
  changed?: Set<string>;
}) {
  const [tab, setTab] = useState<Tab>("shared_drives");
  /** A view filter only: never changes the selection. */
  const [selectedOnly, setSelectedOnly] = useState(false);
  const counts: Record<Tab, number> = { shared_drives: 0, my_drive: 0, shared_with_me: 0 };
  for (const r of rules) if (r.effect === "include") counts[rootOf(r)]++;
  const [nodes, setNodes] = useState<Record<string, Node>>({});
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [views, setViews] = useState<Record<string, RowView>>({});

  /** Loads the first page (`pageToken` null) or the next one. */
  const load = useCallback((listing: Listing, pageToken: string | null) => {
    const key = keyOf(listing);
    const more = pageToken !== null;
    setNodes((n) => ({ ...n, [key]: { ...(more ? (n[key] ?? EMPTY) : EMPTY), loading: true, error: null } }));
    browse(listing, pageToken).then(
      (page) =>
        setNodes((n) => {
          const cur = n[key] ?? EMPTY;
          return {
            ...n,
            [key]: {
              items: more ? [...cur.items, ...page.items] : page.items,
              next: page.next_page_token,
              loading: false,
              error: null,
            },
          };
        }),
      (e) => setNodes((n) => ({ ...n, [key]: { ...(n[key] ?? EMPTY), loading: false, error: String(e) } })),
    );
  }, []);

  const root: Listing = { kind: tab };
  const rootKey = keyOf(root);
  useEffect(() => {
    if (!nodes[rootKey]) load({ kind: tab }, null);
  }, [tab, rootKey, nodes, load]);

  const expand = (rowKey: string, listing: Listing) => {
    const willOpen = !open[rowKey];
    setOpen((o) => ({ ...o, [rowKey]: willOpen }));
    // A folder never loaded is picked up below; one that failed is retried.
    if (willOpen && nodes[keyOf(listing)]?.error) load(listing, null);
  };

  /** Forgets every listing. The tab and any open folders load again. */
  const refresh = () => setNodes({});

  // Walk the visible rows once: collect what the policy module needs, then
  // draw with whatever it last said.
  const visible: { rowKey: string; node: EditorNode }[] = [];
  /** Open folders with nothing loaded yet. */
  const unloaded: Listing[] = [];
  const rows: ReactNode[] = [];
  const emit = (listing: Listing, depth: number, path: string, seen: Set<string>, ctx: Ctx) => {
    const key = keyOf(listing);
    const node = nodes[key] ?? EMPTY;
    const indent = 16 + depth * 24;
    for (const item of node.items) {
      const rowKey = `${path}/${item.id}`;
      const child = childListing(item);
      // A shortcut back to a folder above it would loop forever.
      const loops = child !== null && seen.has(keyOf(child));
      const expandable = child !== null && !loops;
      const isOpen = expandable && !!open[rowKey];
      const en = editorNode(item, ctx);
      if (en) visible.push({ rowKey, node: en });
      const v = views[rowKey];
      const check: Check = v?.check ?? "off";
      // A shortcut in a ticked folder that isn't itself included: say so,
      // since that's exactly where its tick surprises.
      const parent = views[path]?.check;
      const strandedShortcut =
        item.kind === "shortcut" && check === "off" && (parent === "included" || parent === "inherited");
      const name = item.name || "Untitled";
      // "Selected only": what's selected, and the folders on the way to it.
      if (selectedOnly && check === "off") continue;
      const isChanged = !!en && !!changed?.has(en.id);
      rows.push(
        <li
          key={rowKey}
          className={`gh-tree-row gh-tree-row--${v?.check ?? "off"}`}
          style={{ paddingLeft: indent }}
        >
          {expandable ? (
            <button
              type="button"
              className="gh-tree-chev"
              aria-label={`${isOpen ? "Collapse" : "Expand"} ${name}`}
              aria-expanded={isOpen}
              onClick={() => expand(rowKey, child)}
            >
              {isOpen ? <ChevronDownIcon width={20} height={20} /> : <ChevronRightIcon width={20} height={20} />}
            </button>
          ) : (
            <span className="gh-tree-spacer" aria-hidden="true" />
          )}
          {en ? (
            <button
              type="button"
              role="checkbox"
              className="gh-check-hit"
              aria-checked={ARIA[check]}
              aria-label={name}
              disabled={busy || !v}
              onClick={() => onToggle(en)}
            >
              <span className={`gh-check gh-check--${check}`}>
                <Glyph check={check} />
              </span>
            </button>
          ) : (
            <span className="gh-check-hit" aria-hidden="true" title="Gatehouse can't tell what this shortcut points to" />
          )}
          <span
            className={item.kind === "shortcut" ? "gh-tree-icon gh-tree-icon--shortcut" : "gh-tree-icon"}
            aria-hidden="true"
            title={shortcutNote(item)}
          >
            {iconFor(item)}
          </span>
          <span className="gh-tree-name" title={shortcutNote(item)}>
            {name}
            {item.kind === "shortcut" && <span className="gh-visually-hidden"> (shortcut)</span>}
          </span>
          {isChanged && <span className="gh-tag gh-tag--accent">Changed</span>}
          <span className="gh-tree-meta">{meta(item)}</span>
          <span className={`gh-tree-see gh-tree-see--${v?.status ?? "off"}`} title={shortcutNote(item)}>
            {strandedShortcut ? "Not included: shortcut" : v ? STATUS_TEXT[v.status] : ""}
          </span>
        </li>,
      );
      if (isOpen && child && !nodes[keyOf(child)]) unloaded.push(child);
      if (isOpen && child) {
        const next: Ctx = en
          ? { ancestors: [...en.ancestor_ids, en.id], names: [...ctx.names, name], via: en.via_shortcut }
          : { ancestors: [], names: [...ctx.names, name], via: true };
        emit(child, depth + 1, rowKey, new Set(seen).add(keyOf(child)), next);
      }
    }
    const status = (text: ReactNode, extra?: ReactNode) =>
      rows.push(
        <li key={`${path}/#status`} className="gh-tree-row gh-tree-status" style={{ paddingLeft: indent + 36 }}>
          <span className="gh-tree-meta">{text}</span>
          {extra}
        </li>,
      );
    if (node.loading) status("Loading…");
    else if (node.error)
      status(
        node.error,
        <Button kind="tertiary" size="md" onClick={() => load(listing, node.items.length > 0 ? node.next : null)}>
          Try again
        </Button>,
      );
    else if (node.next)
      status(
        "",
        <Button kind="tertiary" size="md" onClick={() => load(listing, node.next)}>
          Show more
        </Button>,
      );
    else if (nodes[key] && node.items.length === 0) status(depth === 0 ? emptyText(tab) : "Empty");
  };
  emit(root, 0, rootKey, new Set([rootKey]), { ancestors: [], names: ROOT_NAMES[tab], via: false });

  const toLoad = JSON.stringify(unloaded);
  useEffect(() => {
    for (const l of JSON.parse(toLoad) as Listing[]) load(l, null);
  }, [toLoad, load]);

  const refreshing = Object.values(nodes).some((n) => n.loading);

  // Ask the core for every visible row's state whenever rules or rows change.
  const request = JSON.stringify({ rules, visible });
  useEffect(() => {
    const { rules: r, visible: vis } = JSON.parse(request) as { rules: Rule[]; visible: typeof visible };
    let stale = false;
    editorRows(
      r,
      vis.map((x) => x.node),
    ).then(
      (out) => {
        if (stale) return;
        const next: Record<string, RowView> = {};
        vis.forEach((x, i) => (next[x.rowKey] = out[i]));
        setViews(next);
      },
      () => {},
    );
    return () => {
      stale = true;
    };
  }, [request]);

  return (
    <section aria-label="Drive tree" className="gh-tree">
      <div className="gh-tree-head">
        <div role="group" aria-label="Where to browse" className="gh-pills">
          {TABS.map((t) => (
            <button
              key={t.tab}
              type="button"
              className="gh-pill"
              aria-pressed={tab === t.tab}
              onClick={() => setTab(t.tab)}
            >
              {t.label}
              <span className="gh-pill-count" aria-label={`, ${counts[t.tab]} selected`}>
                {counts[t.tab]}
              </span>
            </button>
          ))}
        </div>
        <Button kind="tertiary" size="md" Icon={RestartIcon} disabled={refreshing} onClick={refresh}>
          Refresh
        </Button>
      </div>
      <div className="gh-tree-filter">
        <span className="gh-secondary gh-small" id="show-h">
          Show in list
        </span>
        <div role="group" aria-labelledby="show-h" className="gh-segmented">
          <button type="button" aria-pressed={!selectedOnly} onClick={() => setSelectedOnly(false)}>
            Everything
          </button>
          <button type="button" aria-pressed={selectedOnly} onClick={() => setSelectedOnly(true)}>
            Selected only
          </button>
        </div>
      </div>
      <div className="gh-tree-colhead">
        <span className="gh-tree-colhead-name">NAME</span>
        <span className="gh-tree-see">CLAUDE CAN SEE</span>
      </div>
      <ul className="gh-tree-list">{rows}</ul>
      <div className="gh-tree-foot">
        <LockIcon width={16} height={16} />
        <span>Browsing as you. Anything not ticked is refused.</span>
      </div>
    </section>
  );
}

function emptyText(tab: Tab): string {
  switch (tab) {
    case "shared_drives":
      return "You're not a member of any shared drives. Personal Google accounts don't have them.";
    case "my_drive":
      return "Your My Drive is empty.";
    case "shared_with_me":
      return "Nothing has been shared with you.";
  }
}
