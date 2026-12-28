import { useEffect, useState } from "react";
import { api, type ScoresStatus } from "../api";
import { SettingRow } from "./SettingRow";

/** The daily benchmark scores, for the key on Settings' main page and the
 * update under Advanced. */
export function useScores(onError: (e: string) => void) {
  const [status, setStatus] = useState<ScoresStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const fail = (e: unknown) => onError(String(e));
  useEffect(() => {
    api.scoresStatus().then(setStatus).catch(() => {});
  }, []);
  const update = () => {
    setBusy(true);
    return api
      .refreshScores()
      .then(setStatus)
      .catch(fail)
      .finally(() => setBusy(false));
  };
  const removeKey = () =>
    api
      .setAaKey("")
      .then(() => api.scoresStatus().then(setStatus))
      .catch(fail);
  return { status, busy, update, removeKey };
}
type Scores = ReturnType<typeof useScores>;

/** On the main page: the free key, or that it's there. */
export function ScoresKey({ scores, onError }: { scores: Scores; onError: (e: string) => void }) {
  const { status, busy, update, removeKey } = scores;
  const [key, setKey] = useState("");
  const fail = (e: unknown) => onError(String(e));
  return (
    <>
      <h3 className="top-gap">
        Model scores {status && !status.hasAaKey && <span className="muted small">(optional)</span>}
      </h3>
      {status && !status.hasAaKey && (
        <>
          <p className="muted small">
            The lead looks up which AI is best at what by itself. A free key from Artificial Analysis gives it more scores to
            go by. The key stays in this Mac's Keychain, and the scores are for your own use.{" "}
            <button className="link small" onClick={() => api.openAaSignup().catch(fail)}>
              Get a free key
            </button>
          </p>
          <div className="row">
            <input type="password" placeholder="Paste your key" aria-label="Artificial Analysis key" value={key} onChange={(e) => setKey(e.target.value)} />
            <button
              className="ghost small nowrap"
              disabled={!key.trim() || busy}
              onClick={() =>
                api
                  .setAaKey(key)
                  .then(() => {
                    setKey("");
                    update();
                  })
                  .catch(fail)
              }
            >
              Save key
            </button>
          </div>
        </>
      )}
      {status?.hasAaKey && (
        <div className="setting-rows">
          <SettingRow
            name={busy ? "Getting the scores…" : `${status.scoredModels} of your ${status.usableModels} models have scores`}
            line={
              <>
                From{" "}
                <button className="link small" onClick={() => api.openAa().catch(fail)}>
                  Artificial Analysis
                </button>{" "}
                (artificialanalysis.ai), for your own use. Don't publish them or pass them on.
              </>
            }
            control={
              <button className="ghost small" onClick={removeKey}>
                Remove key
              </button>
            }
          />
        </div>
      )}
      <Problems list={status?.problems.filter(aboutKey)} />
    </>
  );
}

/** What went wrong with the key belongs next to it, the rest under Advanced. */
const aboutKey = (problem: string) => problem.startsWith("Artificial Analysis");

function Problems({ list }: { list?: string[] }) {
  if (!list?.length) return null;
  return (
    <ul className="muted small">
      {list.map((p) => (
        <li key={p}>{p}</li>
      ))}
    </ul>
  );
}

/** Under Advanced: how current the daily scores are. */
export function ScoresUpdate({ scores }: { scores: Scores }) {
  const { status, busy, update } = scores;
  const when = status?.fetchedAt ? new Date(status.fetchedAt).toLocaleString([], { dateStyle: "medium", timeStyle: "short" }) : null;
  return (
    <SettingRow
      name="Daily model scores"
      line={when ? `Updated ${when}.` : "Not fetched yet."}
      control={
        <button className="ghost small" disabled={busy} onClick={update}>
          {busy ? "Updating…" : "Update now"}
        </button>
      }
    >
      <Problems list={status?.problems.filter((p) => !aboutKey(p))} />
    </SettingRow>
  );
}
