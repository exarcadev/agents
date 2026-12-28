/** How large the page is drawn (⌘+, ⌘−, ⌘0), saved on this Mac. Done in the
 * page (--zoom in styles.css), because Apple's newest web view offers apps no
 * zoom of its own. The top bar keeps its size: macOS draws the window's
 * buttons in it. */
const STEPS = [0.8, 0.9, 1, 1.1, 1.25, 1.5];
const KEY = "zoom";

export function zoomNow(): number {
  const v = Number(localStorage.getItem(KEY));
  return STEPS.includes(v) ? v : 1;
}

export function applyZoom() {
  document.documentElement.style.setProperty("--zoom", String(zoomNow()));
}

/** One step larger (1) or smaller (-1), or back to the actual size (0). */
export function zoomBy(step: number) {
  const at = STEPS.indexOf(zoomNow()) + step;
  const next = step === 0 ? 1 : STEPS[Math.max(0, Math.min(STEPS.length - 1, at))];
  localStorage.setItem(KEY, String(next));
  applyZoom();
}

/** How much larger the element's getBoundingClientRect is than its own sizes:
 * the zoom, or 1 in older versions of macOS, which take the zoom out. */
export function rectScale(el: HTMLElement): number {
  const zoom = zoomNow();
  const ratio = el.getBoundingClientRect().width / el.offsetWidth;
  return Math.abs(ratio - zoom) < Math.abs(ratio - 1) ? zoom : 1;
}
