import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { Detected } from "../types";
import { closeBeside, useEscape } from "./backdrop";

/** "Disconnect X?": the app stops using it. Signing out is a box you tick,
 *  because Terminal and other apps share that sign-in. */
export function Disconnect({ ai, name, onDone, onClose }: { ai: Detected; name: string; onDone: () => Promise<void>; onClose: () => void }) {
  const [signOut, setSignOut] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The projects whose run would stop; null until known. */
  const [runs, setRuns] = useState<string[] | null>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    cancel.current?.focus();
    api.runsOnAi(ai.kind).then(setRuns).catch((e) => {
      setRuns([]);
      setError(String(e));
    });
  }, [ai.kind]);
  useEscape(() => !busy && onClose());
  const go = async () => {
    setBusy(true);
    setError(null);
    try {
      // A run may have started since you were asked: then you're asked again.
      const now = await api.runsOnAi(ai.kind);
      if (now.some((r) => !runs?.includes(r))) {
        setRuns(now);
        setBusy(false);
        return;
      }
      await api.disconnectAi(ai.kind, signOut);
      await onDone();
      onClose();
    } catch (e) {
      // It may be off already, with only the sign-out left.
      await onDone();
      setError(String(e));
      setBusy(false);
    }
  };
  return (
    <div className="modal-backdrop" {...closeBeside(() => !busy && onClose())}>
      <div className="modal confirm" role="alertdialog" aria-labelledby="off-title" onClick={(e) => e.stopPropagation()}>
        <h2 id="off-title">Disconnect {name}?</h2>
        <p className="small">The app stops using it until you connect it again. Your projects and chats stay.</p>
        {!!runs?.length && (
          <p className="small">
            <b>This stops the run in {runs.join(", ")}.</b>
          </p>
        )}
        <label className="check">
          <input type="checkbox" checked={signOut} disabled={busy} onChange={(e) => setSignOut(e.target.checked)} />
          <span>
            Also sign out, to use another account
            <br />
            <span className="muted small">Signs {ai.label} out on this whole Mac, in Terminal and other apps too.</span>
          </span>
        </label>
        {error && <p className="error small">{error}</p>}
        <div className="row confirm-actions">
          <span className="grow" />
          <button ref={cancel} className="ghost" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button className="danger-fill" disabled={busy || !runs} onClick={go}>
            {busy ? "Disconnecting…" : "Disconnect"}
          </button>
        </div>
      </div>
    </div>
  );
}
