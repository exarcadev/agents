import { closeBeside, useEscape } from "./backdrop";
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { Project } from "../types";

/** "Delete X?": Cancel is the default; the folder stays unless you tick
 *  the box, and even then it only goes to the Trash. */
export function DeleteProject({ project, onDone, onClose }: { project: Project; onDone: () => void; onClose: () => void }) {
  const [trash, setTrash] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  useEffect(() => cancel.current?.focus(), []);
  useEscape(() => !busy && onClose());
  const running = !!project.settings.runActive;
  const short = project.folder.replace(/^\/Users\/[^/]+/, "~").replace(/^\/Volumes\//, "");
  const go = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.removeProject(project.id, trash);
      onDone();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };
  return (
    <div className="modal-backdrop" {...closeBeside(() => !busy && onClose())}>
      <div className="modal confirm" role="alertdialog" aria-labelledby="del-title" onClick={(e) => e.stopPropagation()}>
        <h2 id="del-title">Delete “{project.name}”?</h2>
        {running ? (
          <p className="small">A run is going in this project. Stop it first.</p>
        ) : (
          <>
            <p className="small">
              The project leaves the app. {trash ? "Its folder goes to the Trash" : "Its files stay in"}{" "}
              <span className="results-path" title={project.folder}>
                {short}
              </span>
              .
            </p>
            <label className="check">
              <input type="checkbox" checked={trash} onChange={(e) => setTrash(e.target.checked)} />
              <span>Also move the folder to the Trash</span>
            </label>
          </>
        )}
        {error && <p className="error small">{error}</p>}
        <div className="row confirm-actions">
          <span className="grow" />
          <button ref={cancel} className="ghost" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button className="danger-fill" disabled={busy || running} onClick={go}>
            Delete
          </button>
        </div>
      </div>
    </div>
  );
}
