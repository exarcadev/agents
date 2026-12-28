import { useEffect, useState } from "react";
import { api } from "../api";
import type { ModelPick, ProjectSettings } from "../types";
import { pickLabel } from "./PickModel";

type Deliverable = { path: string; bytes: number; changed?: string };

const size = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : b >= 1e6 ? `${(b / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(b / 1e3))} KB`);

/** The files a run delivered and the project report, once a run finishes. */
export function Results({
  projectId,
  refresh,
  reporter,
  ruledOut,
  onError,
}: {
  projectId: string;
  refresh: number;
  /** The report's model: the lead's, unless you told the lead otherwise. */
  reporter: ModelPick;
  ruledOut?: ProjectSettings["ruledOut"];
  onError: (e: unknown) => void;
}) {
  const [writing, setWriting] = useState(false);
  const [bump, setBump] = useState(0);
  const [files, setFiles] = useState<Deliverable[]>([]);
  const [open, setOpen] = useState(true);
  const [older, setOlder] = useState(0);
  useEffect(() => {
    api.olderReports(projectId).then(setOlder).catch(() => setOlder(0));
    api.deliverables(projectId).then(setFiles).catch(() => setFiles([]));
  }, [projectId, refresh, bump]);
  if (files.length === 0) return null;
  const report = files.find((f) => f.path.endsWith("Project report.md"));
  return (
    <section className="results-card" aria-label="Results">
      <div className="row between">
        <button className="link" onClick={() => setOpen(!open)}>
          <b>Results</b> <span className="muted small">{files.length} file{files.length === 1 ? "" : "s"} · {open ? "hide" : "show"}</span>
        </button>
      </div>
      {open && (
        <ul className="results-list">
          <li className="row results-report">
            <span className="grow">
              <b>Project report</b>{" "}
              <span className="muted small">
                {writing
                  ? "Writing a new report… (the current one stays until it's done)"
                  : report
                    ? `written ${report.changed ?? ""}`
                    : "written automatically when the run finishes"}
              </span>
            </span>
            {/* With its AI ruled out another one writes it, named in the report itself. */}
            {!ruledOut?.includes(reporter.provider.kind) && <span className="muted small">by {pickLabel(reporter)}</span>}
            <button
              className="link muted small"
              disabled={writing}
              title="Write the report again from the notes. The current one is kept in output/reports."
              onClick={async () => {
                setWriting(true);
                try {
                  await api.writeReport(projectId);
                  setBump((n) => n + 1);
                } catch (e) {
                  onError(e);
                } finally {
                  setWriting(false);
                }
              }}
            >
              {report ? "Rewrite" : "Write now"}
            </button>
            {older > 0 && (
              <button
                className="link muted small"
                title="Earlier reports are kept in output/reports when the report is rewritten"
                onClick={() => api.openDeliverable(projectId, "output/reports", false).catch(onError)}
              >
                {older} older version{older === 1 ? "" : "s"}
              </button>
            )}
            {report && !writing && (
              <>
                <button className="small" onClick={() => api.openDeliverable(projectId, report.path, false).catch(onError)}>
                  Open
                </button>
                <button className="ghost small" onClick={() => api.openDeliverable(projectId, report.path, true).catch(onError)}>
                  Show in Finder
                </button>
              </>
            )}
          </li>
          {files.filter((f) => f !== report).map((f) => (
            <li key={f.path} className="row">
              <span className="grow results-path" title={f.path}>
                {f.path}
              </span>
              <span className="muted small">{size(f.bytes)}</span>
              <button className="ghost small" onClick={() => api.openDeliverable(projectId, f.path, false).catch(onError)}>
                Open
              </button>
              <button className="ghost small" onClick={() => api.openDeliverable(projectId, f.path, true).catch(onError)}>
                Show in Finder
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
