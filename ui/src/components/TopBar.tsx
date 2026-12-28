import { useEffect, useRef, useState, type ReactNode } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../api";

const LIGHT_AFTER = 150;
const STAY_LIT = 600;

/** `working`, without the flicker: quick jobs don't light the line, and once lit it stays lit for a moment. */
function useSteady(working: boolean): boolean {
  const [lit, setLit] = useState(false);
  const since = useRef(0);
  useEffect(() => {
    if (working === lit) return;
    const wait = working ? LIGHT_AFTER : Math.max(0, since.current + STAY_LIT - Date.now());
    const t = setTimeout(() => {
      if (working) since.current = Date.now();
      setLit(working);
    }, wait);
    return () => clearTimeout(t);
  }, [working, lit]);
  return lit;
}

/** The one bar across the top of the window, in place of the macOS title bar.
 * The macOS window buttons sit at its left end, then the project's name.
 * The light in its bottom line (from exarca-kit) is full while any agent in
 * the open project works. Empty parts move the window. */
export function TopBar({ working, children }: { working: boolean; children: ReactNode }) {
  const lit = useSteady(working);
  // The window buttons go away in macOS full screen (look.rs says when).
  const [fullScreen, setFullScreen] = useState(false);
  useEffect(() => {
    const un = listen<boolean>("full-screen", (e) => setFullScreen(e.payload));
    // The page may have loaded in full screen.
    un.then(() => api.isFullScreen()).then(setFullScreen).catch(() => {});
    return () => void un.then((f) => f());
  }, []);
  return (
    <header
      className={"topbar ex-bar" + (lit ? " on" : "") + (fullScreen ? " ex-fullscreen" : "")}
      data-tauri-drag-region="deep"
      // Moving the window keeps the focus where it was; a press here should
      // finish what you were typing (a rename), as on the rest of the page.
      onMouseDown={(e) => {
        if (!(e.target as Element).closest("button, input, label")) (document.activeElement as HTMLElement | null)?.blur();
      }}
    >
      {children}
      <span className="ex-line" role="img" aria-label={lit ? "Working" : "At rest"} />
    </header>
  );
}
