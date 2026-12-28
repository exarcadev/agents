import { composing } from "../keys";
import { useEffect, useRef, type MouseEvent } from "react";

let pressed = false;

/** Closes a dialog on a click beside it. It has to start and end there:
    letting go of a slider or a text selection outside the dialog also counts
    as a click on its backdrop. */
export const closeBeside = (onClose: () => void) => ({
  onMouseDown: (e: MouseEvent) => {
    pressed = e.target === e.currentTarget;
  },
  onMouseUp: (e: MouseEvent) => {
    if (e.target !== e.currentTarget) pressed = false;
  },
  onClick: (e: MouseEvent) => {
    if (pressed && e.target === e.currentTarget) onClose();
  },
});

/** Esc closes a dialog, wherever the focus is. Same as its Cancel or Close.
    Null while another dialog is open over it: that one closes first. */
export function useEscape(onClose: (() => void) | null) {
  const latest = useRef(onClose);
  latest.current = onClose;
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (!latest.current || e.key !== "Escape" || e.defaultPrevented || composing(e)) return;
      e.preventDefault();
      // The first Esc only leaves a long text, so one press can't lose it.
      if (e.target instanceof HTMLTextAreaElement) return e.target.blur();
      latest.current();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, []);
}
