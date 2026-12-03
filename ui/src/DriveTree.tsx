// Browse-only Drive tree (M1). Rows load lazily on expand. Checkboxes and
// the "Claude can see" column arrive with the profile editor in M2.
import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Button } from "@vector-im/compound-web";
import ChevronDownIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-down";
import ChevronRightIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-right";
import LockIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock";

import { browse, type BrowseItem, type Listing } from "./api";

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

function iconFor(item: BrowseItem) {
  if (item.kind === "drive") return DRIVE_ICON;
  if (item.kind === "folder" || item.children_of) return FOLDER_ICON;
  if (item.mime_type === "application/vnd.google-apps.spreadsheet") return SHEET_ICON;
  if (item.mime_type === "application/vnd.google-apps.presentation") return SLIDES_ICON;
  return DOC_ICON;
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
  if (item.kind === "shortcut") return item.children_of ? "Shortcut to a folder" : "Shortcut";
  return edited(item.modified_time);
}

export function DriveTree() {
  const [tab, setTab] = useState<Tab>("shared_drives");
  const [nodes, setNodes] = useState<Record<string, Node>>({});
  const [open, setOpen] = useState<Record<string, boolean>>({});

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

  const toggle = (rowKey: string, listing: Listing) => {
    const willOpen = !open[rowKey];
    setOpen((o) => ({ ...o, [rowKey]: willOpen }));
    const node = nodes[keyOf(listing)];
    if (willOpen && (!node || node.error)) load(listing, null);
  };

  const rows: ReactNode[] = [];
  const emit = (listing: Listing, depth: number, path: string, seen: Set<string>) => {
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
      rows.push(
        <li key={rowKey} className="gh-tree-row" style={{ paddingLeft: indent }}>
          {expandable ? (
            <button
              type="button"
              className="gh-tree-chev"
              aria-label={`${isOpen ? "Collapse" : "Expand"} ${item.name}`}
              aria-expanded={isOpen}
              onClick={() => toggle(rowKey, child)}
            >
              {isOpen ? <ChevronDownIcon width={20} height={20} /> : <ChevronRightIcon width={20} height={20} />}
            </button>
          ) : (
            <span className="gh-tree-spacer" aria-hidden="true" />
          )}
          <span className="gh-tree-icon" aria-hidden="true">
            {iconFor(item)}
          </span>
          <span className="gh-tree-name">{item.name || "Untitled"}</span>
          <span className="gh-tree-meta">{meta(item)}</span>
        </li>,
      );
      if (isOpen && child) emit(child, depth + 1, rowKey, new Set(seen).add(keyOf(child)));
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
  emit(root, 0, rootKey, new Set([rootKey]));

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
            </button>
          ))}
        </div>
      </div>
      <div className="gh-tree-colhead">
        <span>NAME</span>
      </div>
      <ul className="gh-tree-list">{rows}</ul>
      <div className="gh-tree-foot">
        <LockIcon width={16} height={16} />
        <span>Browsing as you. Claude can't see any of this until a profile includes it and a session is live.</span>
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
