import { composing } from "../keys";
import { closeBeside, useEscape } from "./backdrop";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { confirm, open } from "@tauri-apps/plugin-dialog";
import { api } from "../api";
import { ready, type Connections } from "../connections";
import { AboutMe } from "./AboutMe";
import { AddAi } from "./AddAi";
import { Appearance } from "./Appearance";
import { ABOUT } from "./ConnectAis";
import { ScoresKey, ScoresUpdate, useScores } from "./Models";
import { PickModel, pickLabel } from "./PickModel";
import { Added, SettingRow, Switch } from "./SettingRow";
import type { Action, Approvals, ModelPick, OtherAi } from "../types";
import type { Project, ProjectSettings as Settings, TeamRules } from "../types";

const ACTIONS: { key: Action; name: string; line: string }[] = [
  { key: "delete", name: "Delete files", line: "Only in the folders agents may change." },
  { key: "sendOut", name: "Send things off this Mac", line: "Git push, publishing and uploads." },
  { key: "sendAudio", name: "Send sound files to Google or OpenAI", line: "So a model that can hear can listen to them." },
];

/** Your ticks since Settings opened, on top of what a card allowed meanwhile. */
function withYourTicks(now: Approvals, before: Approvals, yours: Approvals): Approvals {
  const added = yours.allowed.filter((k) => !before.allowed.includes(k));
  const removed = before.allowed.filter((k) => !yours.allowed.includes(k));
  return {
    full: yours.full === before.full ? now.full : yours.full,
    allowed: [...now.allowed.filter((k) => !removed.includes(k) && !added.includes(k)), ...added],
  };
}

interface Shared {
  connections: Connections;
  /** Opens Connect your AIs over Settings, which keeps what you changed. */
  onConnect: () => void;
  /** Another dialog is open over Settings. */
  covered: boolean;
}

/** The AIs you have, in the names people know, and the ways to add one. */
function YourAis({ connections, onConnect, onEdit }: { connections: Connections; onConnect: () => void; onEdit: (ai: OtherAi | "new") => void }) {
  const { found, others, awake, setDisconnecting } = connections;
  return (
    <>
      <h3>Your AIs</h3>
      {!found && <p className="muted small">Checking…</p>}
      <div className="setting-rows">
        {found?.map((d) => (
          <SettingRow
            key={d.kind}
            name={ABOUT[d.kind].name}
            control={
              ready(d) ? (
                <span className="row">
                  <span className="connect-ok small">✓ Connected</span>
                  <button className="ghost small" aria-label={`Disconnect ${ABOUT[d.kind].name}`} onClick={() => setDisconnecting(d)}>
                    Disconnect
                  </button>
                </span>
              ) : (
                <button className="ghost small" aria-label={`Connect ${ABOUT[d.kind].name}`} onClick={onConnect}>
                  Connect
                </button>
              )
            }
          />
        ))}
        {others.map((o) => (
          <SettingRow
            key={o.id}
            name={o.name}
            line={awake[o.id] === false && "Not running on this Mac right now."}
            control={
              <button className="ghost small" aria-label={`Change ${o.name}`} onClick={() => onEdit(o)}>
                Change
              </button>
            }
          />
        ))}
      </div>
      <button className="link small" onClick={() => onEdit("new")} title="Another agent, a service with an API key, or a free model on this Mac">
        + Add an AI
      </button>
    </>
  );
}

/** The Settings window, and the AI you add or change over it. */
function Window({ connections, onConnect, covered, onClose, error, buttons, children }: Shared & { onClose: () => void; error: string | null; buttons: ReactNode; children: ReactNode }) {
  const [editing, setEditing] = useState<OtherAi | "new" | null>(null);
  const under = covered || !!editing;
  useEscape(under ? null : onClose);
  return (
    <>
      <div className={under ? "modal-backdrop covered" : "modal-backdrop"} {...closeBeside(onClose)}>
        <div className="modal settings" role="dialog" aria-label="Settings" onClick={(e) => e.stopPropagation()}>
          <h2>Settings</h2>
          <YourAis connections={connections} onConnect={onConnect} onEdit={setEditing} />
          {children}
          {error && (
            <p className="error small" role="alert">
              {error}
            </p>
          )}
          <div className="row end top-gap">{buttons}</div>
        </div>
      </div>
      {editing && (
        <AddAi
          ai={editing === "new" ? null : editing}
          leave="Close"
          onClose={() => setEditing(null)}
          onSaved={(list) => {
            connections.setOthers(list);
            setEditing(null);
          }}
        />
      )}
    </>
  );
}

function Look() {
  return (
    <>
      <h3 className="top-gap">
        Appearance <span className="muted small">(every project, changes right away)</span>
      </h3>
      <Appearance />
    </>
  );
}

/** What works well as it is, folded away. */
function Advanced({ children }: { children: ReactNode }) {
  return (
    <details className="advanced-settings">
      <summary>
        Advanced
        <span className="hint"> You can leave all of this as it is.</span>
      </summary>
      {children}
    </details>
  );
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <>
      <h4>{title}</h4>
      <div className="setting-rows">{children}</div>
    </>
  );
}

function AboutMeRow({ onError }: { onError: (e: string) => void }) {
  const [shown, setShown] = useState(false);
  return (
    <SettingRow
      name="About me"
      line="How you like things done. Agents read it in every project."
      control={
        <button className="ghost small" aria-expanded={shown} onClick={() => setShown(!shown)}>
          {shown ? "Hide" : "Edit"}
        </button>
      }
    >
      {shown && <AboutMe onError={onError} />}
    </SettingRow>
  );
}

/** On for everyone. Shown only where it was turned off earlier. */
function NewestModels({ onError }: { onError: (e: string) => void }) {
  const [off, setOff] = useState(false);
  const [on, setOn] = useState(false);
  useEffect(() => {
    api.modelCatalog().then(([, auto]) => setOff(!auto)).catch(() => {});
  }, []);
  if (!off) return null;
  return (
    <Switch
      name="Always use the newest version of each model"
      line="Agents move to it between runs. Off: a card asks you first."
      on={on}
      onChange={(v) => {
        setOn(v);
        api.setAutoUpgradeModels(v).catch((e) => onError(String(e)));
      }}
    />
  );
}

function Licences({ onError }: { onError: (e: string) => void }) {
  return (
    <SettingRow
      name="Open-source licences"
      line="The software this app is built with."
      control={
        <button className="ghost small" onClick={() => api.openLicenses().catch((e) => onError(String(e)))}>
          Show
        </button>
      }
    />
  );
}

/** Settings while no project is open: what counts for every project. */
export function AppSettings(props: Shared & { onClose: () => void }) {
  const [error, setError] = useState<string | null>(null);
  const scores = useScores(setError);
  return (
    <Window {...props} error={error} buttons={<button onClick={props.onClose}>Done</button>}>
      <ScoresKey scores={scores} onError={setError} />
      <Look />
      <Advanced>
        <Group title="Agents">
          <AboutMeRow onError={setError} />
          <NewestModels onError={setError} />
        </Group>
        <Group title="Upkeep">
          <ScoresUpdate scores={scores} />
          <Licences onError={setError} />
        </Group>
        <p className="small muted">Each project has more settings of its own. Open a project, then come back here.</p>
      </Advanced>
    </Window>
  );
}

const gb = (n: number) => (n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : `${Math.round(n / 1e6)} MB`);

async function pickFolders(title: string): Promise<string[]> {
  const picked = await open({ directory: true, multiple: true, title });
  return Array.isArray(picked) ? picked : picked ? [picked] : [];
}

/** Settings with a project open. */
export function ProjectSettings(props: Shared & { project: Project; onSave: (s: Settings) => Promise<void>; onClose: () => void }) {
  const st = props.project.settings;
  // As it was when this opened. A card you answer meanwhile can change these
  // too, and saving must not undo that.
  const opened = useRef(st).current;
  const [rules, setRules] = useState<TeamRules>(st.rules);
  const [approveSplit, setApproveSplit] = useState(st.approveSplit ?? true);
  // Kept as typed, so the box can be cleared while you type a new number.
  const [turnLimit, setTurnLimit] = useState(String(st.turnLimit ?? 30));
  // Unset until you change it here: the lead can save one while this is open.
  const [picked, setChecker] = useState<ModelPick | null>();
  const checker = picked === undefined ? (st.finalChecker ?? null) : picked;
  const [editChecker, setEditChecker] = useState(false);
  const [editRules, setEditRules] = useState(false);
  const [newRule, setNewRule] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [onlyProject, setOnlyProject] = useState(st.sandbox !== false);
  const [warning, setWarning] = useState(false);
  const [cleanOnStop, setCleanOnStop] = useState(st.cleanOnStop !== false);
  const [accountConnectors, setAccountConnectors] = useState(st.accountConnectors === true);
  const [approvals, setApprovals] = useState<Approvals>(st.approvals ?? { full: false, allowed: [] });
  const approvalsAtStart = useRef(approvals);
  const [readOnly, setReadOnly] = useState<string[]>(st.readOnly ?? []);
  const [canChange, setCanChange] = useState<string[]>(st.canChange ?? []);
  const scores = useScores(setError);
  const [disk, setDisk] = useState<{ total: number; build: number; buildDirs: string[] } | null>(null);
  const [cleaning, setCleaning] = useState(false);
  const [log, setLog] = useState<Awaited<ReturnType<typeof api.protectionLog>>>([]);
  const [showLog, setShowLog] = useState(false);
  // Folders kept from agents in every project, set in an older version.
  const [locked, setLocked] = useState<[string[], string[]] | null>(null);
  const [unlocked, setUnlocked] = useState(false);
  useEffect(() => {
    api.diskUse(props.project.id).then(setDisk).catch(() => {});
    api.protectedPaths().then(setLocked).catch(() => {});
    api.protectionLog().then(setLog).catch(() => {});
  }, [props.project.id]);

  const saveAll = async () => {
    setError(null);
    const typed = newRule.trim();
    const limit = Math.min(500, Math.max(1, Math.round(Number(turnLimit)) || (st.turnLimit ?? 30)));
    try {
      if (locked && unlocked) await api.setProtectedPaths(...locked);
      await props.onSave({
        ...st,
        approveSplit,
        turnLimit: limit,
        finalChecker: checker,
        // A rule still in the box counts, with or without Enter.
        rules: typed ? { ...rules, custom: [...rules.custom, typed] } : rules,
        sandbox: onlyProject,
        readOnly,
        canChange,
        cleanOnStop,
        accountConnectors: accountConnectors === (opened.accountConnectors === true) ? st.accountConnectors : accountConnectors,
        approvals: withYourTicks(st.approvals ?? approvalsAtStart.current, approvalsAtStart.current, approvals),
      });
      props.onClose();
    } catch (e) {
      setError(String(e));
    }
  };

  const allowed = ACTIONS.filter((a) => approvals.allowed.includes(a.key));
  const asking = !onlyProject
    ? "With your whole Mac open, agents are told to ask before deleting or sending, whatever you choose here."
    : approvals.full
      ? "Agents delete, publish and send files without asking you."
      : `Agents stop for your OK before commands the app knows are risky.${allowed.length ? ` Allowed without asking: ${allowed.map((a) => a.name.toLowerCase()).join(", ").replace(/google or openai/, "Google or OpenAI").replace("this mac", "this Mac")}.` : ""}`;
  const guards = [...(rules.protected ?? []), ...(rules.hidden ?? []), ...(locked?.flat() ?? [])];
  const removeGuard = (i: number) => {
    const path = guards[i];
    const keep = (l?: string[]) => (l ?? []).filter((p) => p !== path);
    setRules({ ...rules, protected: keep(rules.protected), hidden: keep(rules.hidden) });
    if (locked) setLocked([keep(locked[0]), keep(locked[1])]);
    setUnlocked(true);
  };

  return (
    <Window
      {...props}
      error={error}
      buttons={
        <>
          <button className="ghost" onClick={props.onClose}>
            Cancel
          </button>
          <button onClick={saveAll}>Save</button>
        </>
      }
    >
      <h3 className="top-gap">This project</h3>
      <div className="setting-rows">
        <SettingRow
          name="When agents ask you"
          line={asking}
          control={
            <select aria-label="When agents ask you" value={approvals.full ? "full" : "ask"} onChange={(e) => setApprovals({ ...approvals, full: e.target.value === "full" })}>
              <option value="ask">Before risky things</option>
              <option value="full">Never (full access)</option>
            </select>
          }
        />
        <SettingRow
          name="What agents can use"
          warn={!onlyProject}
          line={
            onlyProject
              ? "macOS blocks agents from your other files, except a few folders their tools need. This is strong protection, but not perfect."
              : "Agents can open, change and delete things anywhere on your Mac, and control your other apps. macOS doesn't stop them."
          }
          control={
            <select aria-label="What agents can use" value={onlyProject ? "project" : "mac"} onChange={(e) => (e.target.value === "mac" ? setWarning(true) : setOnlyProject(true))}>
              <option value="project">Only this project</option>
              <option value="mac">My whole Mac</option>
            </select>
          }
        >
          {warning && (
            <div className="mac-warning" role="alertdialog" aria-label="Let agents use your whole Mac?">
              <b>Let agents use your whole Mac?</b>
              <p className="small">
                In this project, agents could open, change or delete anything your Mac account can, and control your other apps. They're told to ask you first, but macOS won't stop them if they don't.
              </p>
              <p className="small">macOS itself may ask you before an agent controls an app for the first time. A yes there counts for all of Exarca Agents.</p>
              <div className="row end">
                <button className="ghost" onClick={() => { setWarning(false); setOnlyProject(false); }}>
                  Allow my whole Mac
                </button>
                {/* Return lands here. */}
                <button autoFocus onClick={() => setWarning(false)}>
                  Keep only this project
                </button>
              </div>
            </div>
          )}
        </SettingRow>
      </div>
      <ScoresKey scores={scores} onError={setError} />
      <Look />
      <Advanced>
        <Group title="Runs">
          <Switch name="Show me the plan first" line="You see who does what, and why, and say OK before anyone starts." on={approveSplit} onChange={setApproveSplit} />
          <Switch name="Pause near a plan limit" line="A run pauses above 90%, so it doesn't use up your whole plan." on={rules.stopNearLimit !== false} onChange={(v) => setRules({ ...rules, stopNearLimit: v })} />
          <SettingRow
            name="Stop an AI after"
            line="Stops AIs that keep messaging each other in a run, so they don't waste your plan or credits."
            control={
              <span className="row">
                <input className="short" type="number" min={1} max={500} aria-label="Stop an AI after this many messages" value={turnLimit} onChange={(e) => setTurnLimit(e.target.value)} />
                <span className="small muted">messages</span>
              </span>
            }
          />
          <SettingRow
            name="Final check"
            line={checker ? `${pickLabel(checker)} reads the finished work and lists problems.` : "Reads the finished work and lists problems. The lead picks the best model for it and shows it in the plan."}
            control={
              <button className="ghost small" aria-label={editChecker ? "Hide the final check's model" : "Change the final check's model"} aria-expanded={editChecker} onClick={() => setEditChecker(!editChecker)}>
                {editChecker ? "Hide" : "Change"}
              </button>
            }
          >
            {editChecker && (
              <div className="row">
                <PickModel label="Final check" value={checker ?? st.lead} onChange={setChecker} />
                {checker && (
                  <button className="link small" onClick={() => setChecker(null)}>
                    Pick for me
                  </button>
                )}
              </div>
            )}
          </SettingRow>
        </Group>
        {onlyProject && !approvals.full && (
          <Group title="Without asking you, agents may">
            <p className="small muted">ChatGPT agents can't ask, so the first two are refused for them until you turn them on.</p>
            {ACTIONS.map((a) => (
              <Switch
                key={a.key}
                name={a.name}
                line={a.line}
                on={approvals.allowed.includes(a.key)}
                onChange={(v) => setApprovals({ ...approvals, allowed: v ? [...approvals.allowed, a.key] : approvals.allowed.filter((k) => k !== a.key) })}
              />
            ))}
          </Group>
        )}
        <Group title="Agents">
          <AboutMeRow onError={setError} />
          <SettingRow
            name="Your rules"
            line={rules.custom.length ? `Every agent in this project follows ${rules.custom.length === 1 ? "your rule" : `your ${rules.custom.length} rules`}.` : "Anything every agent in this project must follow."}
            control={
              <button className="ghost small" aria-expanded={editRules} onClick={() => setEditRules(!editRules)}>
                {editRules ? "Hide" : "Edit"}
              </button>
            }
          >
            {editRules && (
              <>
                <Added items={rules.custom} label="Remove rule" onRemove={(i) => setRules({ ...rules, custom: rules.custom.filter((_, j) => j !== i) })} />
                <input
                  value={newRule}
                  aria-label="New rule"
                  placeholder="Type a rule, then press Enter"
                  onChange={(e) => setNewRule(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && newRule.trim() && !composing(e)) {
                      setRules({ ...rules, custom: [...rules.custom, newRule.trim()] });
                      setNewRule("");
                    }
                  }}
                />
              </>
            )}
          </SettingRow>
          <Switch
            name="AIs you added are read-only"
            line="They can read this project, not change it. Off: some may change or delete its files without asking."
            on={rules.freeAgentsReadOnly !== false}
            onChange={(v) => setRules({ ...rules, freeAgentsReadOnly: v })}
          />
          {onlyProject && (
            <>
              <SettingRow
                name="More folders to read"
                line="Agents can look in these, never change them."
                control={
                  <button
                    className="ghost small"
                    aria-label="Add a folder to read"
                    onClick={async () => {
                      const list = (await pickFolders("Folders agents may read")).filter((p) => !readOnly.includes(p));
                      if (list.length) setReadOnly([...readOnly, ...list]);
                    }}
                  >
                    Add…
                  </button>
                }
              >
                <Added items={readOnly} label="Remove folder" onRemove={(i) => setReadOnly(readOnly.filter((_, j) => j !== i))} />
              </SettingRow>
              <SettingRow
                name="More folders to change"
                line="Agents can change and delete anything in these. A copy is safer."
                control={
                  <button
                    className="ghost small"
                    aria-label="Add a folder to change"
                    onClick={async () => {
                      const list = (await pickFolders("Folders agents may change")).filter((p) => !canChange.includes(p));
                      if (!list.length) return;
                      const ok = await confirm(`Agents will be able to change or delete anything in:\n\n${list.join("\n")}\n\nA copy is safer. Allow it?`, { kind: "warning", okLabel: "Allow" }).catch(() => false);
                      if (!ok) return;
                      setCanChange([...canChange, ...list]);
                      setReadOnly(readOnly.filter((r) => !list.includes(r)));
                    }}
                  >
                    Add…
                  </button>
                }
              >
                <Added items={canChange} label="Remove folder" onRemove={(i) => setCanChange(canChange.filter((_, j) => j !== i))} />
              </SettingRow>
            </>
          )}
          {(guards.length > 0 || unlocked) && (
            <SettingRow name="Folders kept from agents" line="You chose these in an older version. A × lets agents use them again.">
              <Added items={guards} label="Stop keeping" onRemove={removeGuard} />
            </SettingRow>
          )}
          {opened.accountConnectors && (
            <Switch name="Claude account connectors" line="Such as Google Drive. You allowed these on a card. They use up more of your plan." on={accountConnectors} onChange={setAccountConnectors} />
          )}
          {log.length > 0 && (
            <SettingRow
              name="Blocked attempts"
              line={`${log.length} so far, in all projects.`}
              control={
                <button className="ghost small" aria-expanded={showLog} onClick={() => setShowLog(!showLog)}>
                  {showLog ? "Hide" : "Show"}
                </button>
              }
            >
              {showLog && (
                <div className="protect-log">
                  {log.map((e, i) => (
                    <div key={i} className="protect-row">
                      <span className="muted tiny">{new Date(e.time).toLocaleString()}</span>
                      <span>{e.agent}</span>
                      <span className="muted small">
                        {e.action === "wall" ? "stopped by macOS" : e.action === "read" ? "read" : "change"} · {e.what}
                        {e.path && e.path !== "outside the project" ? ` (${e.path})` : ""}
                      </span>
                      <span className={e.stopped ? "good small" : "bad small"}>{e.stopped ? "blocked" : "not stopped"}</span>
                    </div>
                  ))}
                </div>
              )}
            </SettingRow>
          )}
          <NewestModels onError={setError} />
        </Group>
        <Group title="Upkeep">
          <ScoresUpdate scores={scores} />
          <SettingRow
            name="Temporary files"
            line={disk ? `${gb(disk.build)} in this project. Your results and notes stay.` : "Measuring…"}
            control={
              <button
                className="ghost small"
                disabled={cleaning || !disk || disk.build === 0}
                title={disk?.buildDirs.join("\n")}
                onClick={async () => {
                  setCleaning(true);
                  try {
                    await api.cleanBuildFiles(props.project.id);
                    setDisk(await api.diskUse(props.project.id));
                  } catch (e) {
                    setError(String(e));
                  } finally {
                    setCleaning(false);
                  }
                }}
              >
                {cleaning ? "Clearing…" : "Clear"}
              </button>
            }
          />
          <Switch name="Clear them when I stop a run" on={cleanOnStop} onChange={setCleanOnStop} />
          <Licences onError={setError} />
        </Group>
      </Advanced>
    </Window>
  );
}
