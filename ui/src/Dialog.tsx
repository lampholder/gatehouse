// A modal dialog with a title and a close button.
import { useEffect, useRef } from "react";
import CloseIcon from "@vector-im/compound-design-tokens/assets/web/icons/close";

export function Dialog({
  title,
  onClose,
  children,
  wide,
}: {
  title: string;
  onClose: () => void;
  children: React.ReactNode;
  wide?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current;
    d?.showModal();
    return () => d?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className={wide ? "gh-dialog gh-dialog--wide" : "gh-dialog"}
      aria-label={title}
      onClose={onClose}
    >
      <div className="gh-dialog-head">
        <h2 className="gh-h2">{title}</h2>
        <button type="button" className="gh-icon-button" aria-label="Close" onClick={onClose}>
          <CloseIcon width={20} height={20} />
        </button>
      </div>
      {children}
    </dialog>
  );
}
