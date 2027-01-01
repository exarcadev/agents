import { useLayoutEffect, type RefObject } from "react";

/** Makes a text box as tall as what's in it, up to its limit in the style
 * sheet. Only past that limit does it scroll: at some zoom levels a rounded
 * height is a hair too small, and the box would show a scroll bar it
 * doesn't need. Empty, it has the style sheet's height. */
export function grow(el: HTMLTextAreaElement) {
  el.style.overflowY = "hidden";
  el.style.height = "";
  if (!el.value) return;
  el.style.height = `${el.scrollHeight + el.offsetHeight - el.clientHeight}px`;
  if (el.scrollHeight > el.clientHeight + 2) el.style.overflowY = "auto";
}

/** Keeps a box's height right as you type (`deps`), as it gets wider or
 * narrower, and when the zoom or the chat's text size changes (both are set
 * on the page's root). */
export function useGrow(box: RefObject<HTMLTextAreaElement | null>, deps: unknown[]) {
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    grow(el);
    let width = el.offsetWidth;
    const watch = new ResizeObserver(() => {
      if (el.offsetWidth === width) return;
      width = el.offsetWidth;
      grow(el);
    });
    watch.observe(el);
    const sizes = new MutationObserver(() => grow(el));
    sizes.observe(document.documentElement, { attributes: true, attributeFilter: ["style"] });
    return () => {
      watch.disconnect();
      sizes.disconnect();
    };
  }, deps);
}
