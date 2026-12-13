// A small dropdown menu: a button, and a list that closes on a choice,
// Escape or a click outside.
import { useEffect, useRef, useState, type ReactNode } from "react";

export interface MenuItem {
  label: string;
  /** A line under the label, saying what it does. */
  description?: string;
  onSelect: () => void;
  disabled?: boolean;
  /** Why it's disabled, shown on hover and read out. */
  hint?: string;
  critical?: boolean;
  /** A divider above this item. */
  divider?: boolean;
}

export function Menu({
  label,
  button,
  className,
  items,
  align = "end",
  disabled,
}: {
  /** The button's accessible name. */
  label: string;
  button: ReactNode;
  className: string;
  items: MenuItem[];
  align?: "start" | "end";
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const outside = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", outside);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("mousedown", outside);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);
  return (
    <div className="gh-menu" ref={ref}>
      <button
        type="button"
        className={className}
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={disabled}
        onClick={() => setOpen((o) => !o)}
      >
        {button}
      </button>
      {open && (
        <ul className={`gh-menu-list gh-menu-list--${align}`} role="menu">
          {items.map((i) => (
            <li key={i.label} role="none" className={i.divider ? "gh-menu-divided" : undefined}>
              <button
                type="button"
                role="menuitem"
                className={i.critical ? "gh-menu-item gh-menu-item--critical" : "gh-menu-item"}
                disabled={i.disabled}
                title={i.hint}
                onClick={() => {
                  setOpen(false);
                  i.onSelect();
                }}
              >
                {i.label}
                {i.description && <span className="gh-menu-desc">{i.description}</span>}
                {i.disabled && i.hint && <span className="gh-menu-hint">{i.hint}</span>}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
