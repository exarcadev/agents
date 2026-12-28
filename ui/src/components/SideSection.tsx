import { useState, type ReactNode } from "react";

/** Whether a sidebar list is open. It's open until you close it, and stays as
 * you left it. */
export function useOpen(key: string): [boolean, (open: boolean) => void] {
  const [open, setOpen] = useState(() => localStorage.getItem(key) !== "closed");
  return [
    open,
    (now) => {
      localStorage.setItem(key, now ? "open" : "closed");
      setOpen(now);
    },
  ];
}

interface Heading {
  title: string;
  count: number;
  open: boolean;
  onOpen: (open: boolean) => void;
  /** Shows a small + that adds one, also while the list is closed. */
  onAdd?: () => void;
  addLabel?: string;
  addTitle?: string;
}

/** A sidebar heading that opens and closes its list in one click. */
export function SideHeading({ title, count, open, onOpen, onAdd, addLabel, addTitle }: Heading): ReactNode {
  return (
    <div className={onAdd ? "side-head adds" : "side-head"}>
      <button className="side-heading" aria-expanded={open} onClick={() => onOpen(!open)}>
        <span className="section-label">{title}</span>
        {!open && <span className="tiny muted side-count">{count}</span>}
        <svg className="side-arrow" width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M3 1.5L6.5 5L3 8.5" />
        </svg>
      </button>
      {onAdd && (
        <button className="icon side-add" aria-label={addLabel} title={addTitle} onClick={onAdd}>
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
            <path d="M6 1.5V10.5M1.5 6H10.5" />
          </svg>
        </button>
      )}
    </div>
  );
}
