import { useState } from "react";
import { ready, type Connections } from "../connections";
import type { OtherAi } from "../types";
import { AddAi } from "./AddAi";

/** Are the official CLIs (Claude Code, Codex, Antigravity, Grok Build) installed and signed
 *  in? Below them, the AIs you added yourself. The lead picks from all of these. */
export function ConnectAgents({ connections, onConnect }: { connections: Connections; onConnect: () => void }) {
  const { found, progress, checking, recheck, updates, updating, update, others, setOthers, awake } = connections;
  const [editing, setEditing] = useState<OtherAi | "new" | null>(null);

  return (
    <div className="connections" title="The app uses the official tools you already sign in to with your plans.">
      <div className="row between">
        <span className="section-label">Connections</span>
        <button className="icon tiny" onClick={recheck} disabled={checking} aria-label="Check again" title="Check again (also re-reads each tool's model list)">
          {checking ? "…" : "↻"}
        </button>
      </div>
      {!found && <div className="muted tiny conn-row">Checking…</div>}
      {found?.map((d) => {
        const newer = ready(d) && updates.find((u) => u.kind === d.kind);
        return (
          <div className="conn-row" key={d.kind} title={`${d.label} · ${d.plan}${d.version ? ` · ${d.version}` : ""}`}>
            <span className={"conn-dot " + (ready(d) ? "ok" : d.installed ? "todo" : "missing")} />
            <span className="grow">{d.label}</span>
            {newer ? (
              <button
                className="ghost tiny"
                aria-label={`Update the connector for ${d.label}`}
                title={`A newer connector for ${d.label} is out (${newer.from} → ${newer.to}). It can bring newer models. The app tries it first and keeps the old one if it doesn't work.`}
                disabled={!!updating}
                onClick={() => update(d.kind)}
              >
                {updating === d.kind ? "Updating…" : "Update"}
              </button>
            ) : ready(d) ? (
              <button className="ghost tiny quiet" aria-label={`${d.label} is ready. Disconnect or switch account`} title="Disconnect or switch account" onClick={onConnect}>
                Ready
              </button>
            ) : (
              <button className="ghost tiny" aria-label={`Connect ${d.label}`} onClick={onConnect}>
                {progress[d.kind]?.running ? "Working…" : !d.installed || d.disconnected ? "Connect" : d.signedIn === false ? "Sign in" : "Finish setup"}
              </button>
            )}
          </div>
        );
      })}
      {others.map((o) => (
        <button className="conn-row other-ai" key={o.id} onClick={() => setEditing(o)} title={`${o.name}${o.goodFor ? ` · ${o.goodFor}` : ""}. Click to change or remove.`}>
          <span className={"conn-dot " + (awake[o.id] === false ? "off" : "ok")} />
          <span className="grow">{o.name}</span>
          <span className="tiny muted">{awake[o.id] === false ? "Not running" : awake[o.id] ? "Ready" : "Added"}</span>
        </button>
      ))}
      <button className="link muted small add-ai" onClick={() => setEditing("new")} title="Connect another agent, a service with an API key, or a free model on this Mac. The lead can then give it parts.">
        + Add an AI
      </button>
      {editing && (
        <AddAi
          ai={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
          onSaved={(list) => {
            setOthers(list);
            setEditing(null);
          }}
        />
      )}
    </div>
  );
}
