import { useLayoutEffect, useRef } from "react";
import { shortcutsHtml } from "../exarca-kit/kit.js";
import { groups } from "../shortcuts.json";
import { closeBeside } from "./backdrop";

const LIST = { __html: shortcutsHtml(groups) };

/** Help > Keyboard Shortcuts (⌘/): the list of keys, over
 *  whatever is open. scripts/check-shortcuts.mjs keeps it in step with the app. */
export function Shortcuts({ onClose }: { onClose: () => void }) {
  const back = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useLayoutEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const list = back.current!.querySelector<HTMLElement>(".ex-shortcuts")!;
    const button = list.querySelector<HTMLElement>(".ex-close")!;
    list.focus();
    // Before anything else sees the key: the app's own shortcuts rest while
    // the list is open, and Esc closes only the list.
    const key = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Escape") {
        e.preventDefault();
        close.current();
      } else if (e.key === "Tab") {
        // The close button is the only stop.
        e.preventDefault();
        button.focus();
      }
    };
    window.addEventListener("keydown", key, true);
    return () => {
      window.removeEventListener("keydown", key, true);
      before?.focus();
    };
  }, []);
  const beside = closeBeside(onClose);
  return (
    <div
      ref={back}
      className="ex-shortcuts-back"
      {...beside}
      onClick={(e) => {
        if ((e.target as Element).closest(".ex-close")) onClose();
        else beside.onClick(e);
      }}
      dangerouslySetInnerHTML={LIST}
    />
  );
}
