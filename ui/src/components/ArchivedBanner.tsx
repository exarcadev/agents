import { useEffect, useState } from "react";
import { api } from "../api";

const mb = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`);

/** An archived project: read-only, results still viewable, build files can go. */
export function ArchivedBanner({ projectId, onUnarchive, onError }: { projectId: string; onUnarchive: () => void; onError: (e: unknown) => void }) {
  const [build, setBuild] = useState(0);
  useEffect(() => {
    api.diskUse(projectId).then((d) => setBuild(d.build)).catch(() => setBuild(0));
  }, [projectId]);
  return (
    <div className="archived-banner row">
      <span className="grow">
        <b>Archived.</b> <span className="muted">Read-only: nothing runs and the agents can't be messaged. Results and the report stay here.</span>
      </span>
      {build > 0 && (
        <button
          className="ghost small"
          title="Deletes build files the team can recreate (e.g. target/, node_modules/). Your results and notes stay."
          onClick={() =>
            api
              .cleanBuildFiles(projectId)
              .then(() => setBuild(0))
              .catch(onError)
          }
        >
          Free {mb(build)} of build files
        </button>
      )}
      <button className="small" onClick={onUnarchive}>
        Unarchive
      </button>
    </div>
  );
}
