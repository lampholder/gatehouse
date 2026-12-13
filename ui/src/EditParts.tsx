// Pieces both edit screens share (rework handoff 2.0, 4.1, 4.2): the title
// row with its round back button, and the "What Claude can do" settings
// list: one capability per row, controls lined up on the right.
import { useId, type ReactNode } from "react";
import { ToggleInput } from "@vector-im/compound-web";
import ChevronLeftIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-left";
import CheckIcon from "@vector-im/compound-design-tokens/assets/web/icons/check";
import LockIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock";

import type { Profile } from "./api";

export function EditHeader({ title, profile, onBack }: { title: string; profile: Profile; onBack: () => void }) {
  return (
    <header className="gh-ppage-head">
      <div className="gh-titlerow gh-titlerow--back">
        <button
          type="button"
          className="gh-icon-button gh-icon-button--round gh-icon-button--outline"
          aria-label={`Back to ${profile.name}`}
          onClick={onBack}
        >
          <ChevronLeftIcon width={20} height={20} />
        </button>
        <h1 className="gh-ppage-name">{title}</h1>
      </div>
      <p className="gh-ppage-sub gh-ppage-sub--back">
        {profile.name}, version {profile.version}. Nothing changes for Claude until you save.
      </p>
    </header>
  );
}

export function CapList({ children }: { children: ReactNode }) {
  return <ul className="gh-caps">{children}</ul>;
}

/** One capability: name and description on the left, control on the right.
 * `sub` indents it under the row above. Extra content goes under it. */
export function CapRow({
  name,
  description,
  control,
  sub,
  children,
}: {
  name: string;
  description: ReactNode;
  control: (labelledBy: string) => ReactNode;
  sub?: boolean;
  children?: ReactNode;
}) {
  const id = useId();
  return (
    <li className={sub ? "gh-cap gh-cap--sub" : "gh-cap"}>
      <div className="gh-cap-row">
        <div className="gh-cap-text">
          <span id={id} className="gh-cap-name">
            {name}
          </span>
          <span className="gh-cap-desc">{description}</span>
        </div>
        <div className="gh-cap-control">{control(id)}</div>
      </div>
      {children}
    </li>
  );
}

export const alwaysOn = () => (
  <span className="gh-cap-fixed">
    <CheckIcon width={16} height={16} aria-hidden="true" />
    Always on
  </span>
);

export const locked = (label: string, critical = false, title?: string) => (
  <span className={critical ? "gh-cap-fixed gh-cap-fixed--critical" : "gh-cap-fixed"} title={title}>
    <LockIcon width={16} height={16} aria-hidden="true" />
    {label}
  </span>
);

export function switchControl(checked: boolean, disabled: boolean, onChange: (on: boolean) => void, title?: string) {
  const Control = (labelledBy: string) => (
    <span title={title}>
      <ToggleInput
        aria-labelledby={labelledBy}
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
    </span>
  );
  return Control;
}
