import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { composing } from "../keys";
import { rectScale } from "../zoom";
import { micBusy } from "./MicButton";

/** Your message while you change it: its bubble is a text box, with Cancel
 * and Send edit right under it. `pressed`: you just pressed Edit, so the
 * keyboard goes here. */
export function EditBubble({ text, busy, pressed, onText, onCancel, onSend }: { text: string; busy: boolean; pressed: RefObject<boolean>; onText: (t: string) => void; onCancel: () => void; onSend: () => void }) {
  const box = useRef<HTMLTextAreaElement>(null);
  const whole = useRef<HTMLDivElement>(null);
  // Grows with what you type, and the buttons under it stay in sight. Only
  // the chat scrolls: scrollIntoView would also slide the columns sideways.
  useLayoutEffect(() => {
    const el = box.current;
    const list = whole.current?.closest(".messages");
    if (!el || !whole.current || !list) return;
    el.style.height = "";
    el.style.height = `${el.scrollHeight + el.offsetHeight - el.clientHeight}px`;
    const hidden = whole.current.getBoundingClientRect().bottom + 8 - list.getBoundingClientRect().bottom;
    if (hidden > 0) list.scrollTop += hidden / rectScale(whole.current);
  }, [text]);
  useEffect(() => {
    if (!pressed.current) return;
    pressed.current = false;
    const el = box.current;
    el?.focus({ preventScroll: true });
    el?.setSelectionRange(el.value.length, el.value.length);
  }, []);
  return (
    <div className="edit-bubble" ref={whole}>
      <textarea
        ref={box}
        aria-label="Your message"
        value={text}
        readOnly={busy}
        onChange={(e) => onText(e.target.value)}
        onKeyDown={(e) => {
          if (composing(e)) return;
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            onSend();
          } else if (e.key === "Escape" && !busy && !micBusy()) {
            // While a mic listens, Esc is for the mic.
            e.stopPropagation();
            onCancel();
          }
        }}
      />
      <div className="row end">
        <span className="muted tiny grow">The agent gets it as a correction.</span>
        <button className="ghost small" onClick={onCancel} disabled={busy}>
          Cancel
        </button>
        <button className="small" onClick={onSend} disabled={busy || !text.trim()}>
          Send edit
        </button>
      </div>
    </div>
  );
}
