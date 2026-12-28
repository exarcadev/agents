import { useCallback, useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { rectScale, zoomNow } from "../zoom";
import { api } from "../api";

/** A paperclip line icon. */
function Clip() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <path transform="rotate(40 12 12)" d="M9.5 8v7.5a2.5 2.5 0 0 0 5 0V6.5a4 4 0 0 0-8 0v9a5.5 5.5 0 0 0 11 0V8" />
    </svg>
  );
}

/** Files attached to the What: copied into the project's vault so every
 * agent (and Clarify) sees them. Drop files on the What box or use the clip. */
export function Attachments({ projectId, dropZone, readOnly, onError }: { projectId: string; dropZone: React.RefObject<HTMLElement | null>; /** An archived project: look, but add or remove nothing. */ readOnly?: boolean; onError: (e: string) => void }) {
  const [files, setFiles] = useState<string[]>([]);
  const [over, setOver] = useState(false);
  const reload = useCallback(() => api.attachments(projectId).then(setFiles).catch(() => {}), [projectId]);
  useEffect(() => {
    reload();
  }, [reload]);
  const add = useCallback(
    (paths: string[]) => {
      if (paths.length && !readOnly)
        api
          .attachFiles(projectId, paths)
          .then((names) => {
            if (names.length < paths.length) onError("Not everything was attached: only files can be, not folders. To add a folder, compress it first.");
            return reload();
          })
          .catch((e) => onError(String(e)));
    },
    [projectId, readOnly, reload, onError],
  );
  const zone = useRef(dropZone);
  zone.current = dropZone;
  useEffect(() => {
    const inside = (x: number, y: number) => {
      const el = zone.current.current;
      if (!el) return false;
      const r = el.getBoundingClientRect();
      const s = (window.devicePixelRatio || 1) * (zoomNow() / rectScale(el));
      return x / s >= r.left && x / s <= r.right && y / s >= r.top && y / s <= r.bottom;
    };
    const un = getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "over") setOver(!readOnly && inside(p.position.x, p.position.y));
      else if (p.type === "drop") {
        setOver(false);
        if (inside(p.position.x, p.position.y)) add(p.paths);
      } else setOver(false);
    });
    return () => {
      un.then((f) => f());
    };
  }, [add]);
  useEffect(() => {
    zone.current.current?.classList.toggle("drop-over", over);
  }, [over]);

  return (
    <div className="attach-row">
      {!readOnly && <button
        className="ghost clip"
        title="Attach files (or drop them on the box): reference tracks, screenshots, docs, PDFs"
        aria-label="Attach files"
        onClick={async () => {
          const picked = await open({ multiple: true, title: "Attach to the What" });
          add(Array.isArray(picked) ? picked : picked ? [picked] : []);
        }}
      >
        <Clip />
      </button>}
      {files.map((f) => (
        <span className="chip" key={f} title={f}>
          {f}
          {!readOnly && <button className="icon" aria-label={`Remove ${f}`} onClick={() => api.detachFile(projectId, f).then(reload).catch((e) => onError(String(e)))}>
            ×
          </button>}
        </span>
      ))}
    </div>
  );
}
