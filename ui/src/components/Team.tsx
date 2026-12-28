import { draftOf, keepDraft } from "../drafts";
import { useEffect, useLayoutEffect, useRef, useState, type Dispatch, type RefObject, type SetStateAction } from "react";
import { confirm } from "@tauri-apps/plugin-dialog";
import { api } from "../api";
import type { Agent, AgentStatus, ChatMessage, ModelPick, Project, ResearchStatus, Usage } from "../types";
import { AgentPanel } from "./AgentPanel";
import { Attachments } from "./Attachments";
import { MicButton, appendSpoken, micBusy } from "./MicButton";
import { NeedsYou } from "./NeedsYou";
import { PickModel, pickLabel } from "./PickModel";

interface Common {
  project: Project;
  agents: Agent[];
  status: Record<string, AgentStatus>;
  usage: Record<string, Usage>;
  walls: Record<string, boolean>;
  messages: ChatMessage[];
  pending: ChatMessage[];
  onEditAgent: (a: Agent) => void;
  onError: (e: string) => void;
  /** Opens "Something not working?". */
  onTrouble: () => void;
  /** Set while a new project's What is typed but not saved: saves it (Start run calls it first). */
  unsavedWhat: RefObject<(() => Promise<boolean>) | null>;
}

const isBusy = (status: Record<string, AgentStatus>, a?: Agent) => !!a && ["working", "starting"].includes(status[a.id]);

/** What you're writing in the What box, by project id (none: not editing). */
type WhatDrafts = Record<string, string | undefined>;

const FINISH_TALKING = "Finish talking first: stop the mic, then try again.";

/** The What (a chat with the lead you picked), then one column per agent
 * the lead gave a part, then the final check. Left to right, side by side. */
export function Team(props: Common & { research: ResearchStatus | null; onLead: (pick: ModelPick) => void; /** Opens a note on the Notes page. */ onNote: (path: string) => void }) {
  const { project } = props;
  // Just after a switch the last project's agents can still be here.
  const agents = props.agents.filter((a) => a.projectId === project.id);
  const lead = agents.find((a) => a.id === project.settings.leadAgentId) ?? agents.find((a) => a.config.role.id === "lead");
  const parts = agents.filter((a) => a.id !== lead?.id && a.config.role.id !== "final-check");
  const check = agents.find((a) => a.config.role.id === "final-check");
  // Kept here, not in the column, which starts over for each project.
  const [whatDrafts, setWhatDrafts] = useState<WhatDrafts>(() => JSON.parse(draftOf("what") ?? "{}"));
  useEffect(() => keepDraft("what", JSON.stringify(whatDrafts)), [whatDrafts]);
  const leadBusy = isBusy(props.status, lead);
  return (
    <div className="columns">
      <WhatColumn key={project.id} {...props} lead={lead} onPage={props.onNote} drafts={whatDrafts} setDrafts={setWhatDrafts} />
      {parts.map((a) => (
        <AgentColumn key={a.id} {...props} agent={a} onPage={props.onNote} />
      ))}
      {check && <AgentColumn key={check.id} {...props} agent={check} onPage={props.onNote} />}
      {parts.length === 0 && (
        <div className="column-empty muted small">
          {project.settings.runActive
            ? leadBusy
              ? props.research?.needed
                ? "The lead is checking which models are best for this. It takes a few minutes and happens about once a week. Then each part of the work gets its own column here."
                : "The lead is splitting the work. Each part gets its own column here."
              : "Each part of the work gets its own column here, once the lead has split it."
            : "When you start the run, the lead splits the work into parts and picks the best model for each. Each part gets its own column here."}
        </div>
      )}
    </div>
  );
}

/** A card still waiting on you: shown as a card, not also in the chat. */
function waiting(m: ChatMessage): boolean {
  return m.kind.type === "permission" && !m.kind.resolved;
}

function pagePath(a: Agent): string {
  return `Agents/${a.name.replace(/[/\\:*?"<>|#^[\]]/g, " ").replace(/\s+/g, " ").trim()}.md`;
}

/** Sends a message; false (with the reason shown) when it didn't go through. */
function sendTo(agentId: string, text: string, onError: (e: string) => void): Promise<boolean> {
  return api.sendMessage(agentId, text).then(
    () => true,
    (e) => {
      onError(String(e));
      return false;
    },
  );
}

/** The What: the lead picker, the What and checklist the lead saved, files,
 * and your chat with the lead. Status lines from the hub show here too. */
function WhatColumn(props: Common & { lead?: Agent; research: ResearchStatus | null; onLead: (pick: ModelPick) => void; onPage: (p: string) => void; drafts: WhatDrafts; setDrafts: Dispatch<SetStateAction<WhatDrafts>> }) {
  const { project, lead, messages, pending } = props;
  const s = project.settings;
  const box = useRef<HTMLDivElement>(null);
  const { drafts, setDrafts } = props;
  const draft = drafts[project.id];
  const setDraft = (next: string | undefined | ((d: string) => string)) =>
    setDrafts((all) => ({ ...all, [project.id]: typeof next === "function" ? next(all[project.id] ?? "") : next }));
  // Once the What is saved the lead shows in the header; its picker folds away.
  const [picking, setPicking] = useState(false);
  // A long What folds to a few lines so the chat below keeps its room.
  const [whatOpen, setWhatOpen] = useState(false);
  const [whatLong, setWhatLong] = useState(false);
  // Kept as state, not a ref: the box is a new element when the column
  // switches layout (say, once the lead has started).
  const [whatBox, setWhatBox] = useState<HTMLDivElement | null>(null);
  // Measured, not guessed: it folds only when it really runs past the fold.
  useLayoutEffect(() => {
    const el = whatBox;
    if (!el || whatOpen) return;
    const measure = () => setWhatLong(el.scrollHeight > el.clientHeight + 4);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [whatBox, s.goal, s.doneCriteria, whatOpen]);
  const done = s.doneCriteria.filter((d) => d.checked).length;
  const showPick = !s.archived && (!s.goal.trim() || picking);
  const running = !!s.runActive;
  const chat = messages.filter((m) => !waiting(m) && ((lead && m.agentId === lead.id) || (m.agentId === null && m.kind.type === "board")));
  const needs = pending.filter((m) => !m.agentId || m.agentId === lead?.id);
  const research = props.research;
  // The lead's last word is an error: another connected AI can take over.
  // (Changing its settings adds a line after the error.)
  const last = messages.filter((m) => lead && m.agentId === lead.id && !(m.kind.type === "system" && m.text.startsWith("Settings changed"))).at(-1);
  const failed = !s.archived && !isBusy(props.status, lead) && last?.kind.type === "system" && last.text.startsWith("Error: ") ? last.id : null;
  // The model it failed on, to tell once another one is saved.
  const [failedOn, setFailedOn] = useState<{ error: string; model: string } | null>(null);
  const model = `${JSON.stringify(s.lead.provider)} ${s.lead.model}`;
  const changed = !!failed && failedOn?.error === failed && failedOn.model !== model;
  const picker = useRef<HTMLDivElement>(null);
  const trouble = (expand: () => void) => failed && (
    <div className="lead-failed" role="status">
      {changed ? (
        <span className="grow">The lead is changed. Send your message again.</span>
      ) : (
        <button
          className="small"
          onClick={() => {
            expand();
            setPicking(true);
            // Straight to the list, also when it was open already.
            setTimeout(() => {
              const list = picker.current?.querySelector("select");
              list?.scrollIntoView({ block: "nearest" });
              list?.focus();
            });
          }}
          title="Let another connected AI take over as the lead"
        >
          Change lead
        </button>
      )}
      <button className="link small" onClick={props.onTrouble}>
        Something not working?
      </button>
    </div>
  );
  // The lead has never been started or messaged: Send with an empty box gives
  // it the What, saving it first if needed. A run, even a stopped one, already
  // gave it, and leaves lead messages or agents behind.
  const fresh =
    !running &&
    !s.runFinished &&
    !s.archived &&
    lead?.projectId === project.id &&
    props.agents.every((a) => a.id === lead.id) &&
    messages.every((m) => m.projectId === project.id && m.agentId !== lead.id);
  const goal = s.goal.trim();
  // A new project starts with an open What box.
  const editing = !s.archived && (draft !== undefined || (fresh && !goal));
  const typed = (draft ?? "").trim();
  const unsent = fresh ? (editing ? typed : goal) : "";
  const saveWhat = async () => {
    if (micBusy()) {
      props.onError(FINISH_TALKING);
      return false;
    }
    try {
      await api.changeGoal(project.id, typed);
    } catch (e) {
      props.onError(String(e));
      return false;
    }
    // Keep anything typed while it was saving.
    setDrafts((all) => ((all[project.id] ?? "").trim() === typed ? { ...all, [project.id]: undefined } : all));
    return true;
  };
  const whatUnsaved = fresh && !!typed && typed !== goal;
  props.unsavedWhat.current = whatUnsaved ? saveWhat : null;
  const top = showPick && (
    <div className="part-top">
      <div className="lead-pick" ref={picker}>
        <span className="muted small">Model</span>
        <PickModel
          label="Lead"
          savesAtOnce
          value={s.lead}
          onChange={(pick) => {
            if (failed && failedOn?.error !== failed) setFailedOn({ error: failed, model });
            props.onLead(pick);
          }}
        />
        {picking && (
          <button className="link muted tiny" onClick={() => setPicking(false)}>
            Done
          </button>
        )}
      </div>
      {running && <div className="muted tiny">Changing the lead during a run starts a fresh session for it.</div>}
    </div>
  );
  const what = (
    <section className={"sect what" + (editing ? " editing" : "")} ref={box} aria-label="What">
      <div className="sect-head">
        <span className="sect-title">What</span>
        {!editing && goal && !s.archived && (
          <button
            className="link muted small"
            title={running || s.runFinished ? "Edit the What yourself. The lead is told and updates the parts." : "Edit the What yourself"}
            onClick={() => setDraft(s.goal)}
          >
            Edit
          </button>
        )}
      </div>
      <div className="what-top">
        <div className="what-summary">
          {editing ? (
            <>
              <label className="what-edit">
                <textarea
                  rows={5}
                  value={draft ?? ""}
                  aria-label="The What"
                  placeholder={goal ? undefined : "What do you want made?"}
                  onChange={(e) => setDraft(e.target.value)}
                />
                <MicButton key={project.id} className="in-box" onText={(t) => setDraft((d) => appendSpoken(d, t))} />
              </label>
              <div className="row end">
                {goal && (
                  <button className="ghost small" onClick={() => setDraft(undefined)}>
                    Cancel
                  </button>
                )}
                <button
                  className="small"
                  disabled={!typed || typed === goal}
                  onClick={saveWhat}
                >
                  Save
                </button>
              </div>
            </>
          ) : goal ? (
            <>
              <div ref={setWhatBox} className={"what-fold" + (whatOpen ? "" : " folded") + (whatLong ? " long" : "")}>
                <div className="what-text">{s.goal}</div>
                {s.doneCriteria.length > 0 && (
                  <ul className="checklist">
                    {s.doneCriteria.map((d, i) => (
                      <li key={i} className={d.checked ? "done" : ""}>
                        {d.text}
                      </li>
                    ))}
                  </ul>
                )}
              </div>
              {(whatLong || whatOpen) && (
                <button className="link muted small what-more" onClick={() => setWhatOpen((o) => !o)}>
                  {whatOpen
                    ? "Show less"
                    : `Show all${done ? ` · ${done} of ${s.doneCriteria.length} done` : ""}`}
                </button>
              )}
            </>
          ) : (
            <div className="muted small">
              {s.archived
                ? "This project was archived before it had a What."
                : "Tell the lead what you want below. It asks you questions if it needs to, then saves the What and a success checklist here."}
            </div>
          )}
        </div>
        <Attachments projectId={project.id} dropZone={box} readOnly={s.archived} onError={props.onError} />
        {/* During a run the chat says it. */}
        {research && !(research.needed && running) && (
          <div className="muted tiny research-line" title={research.reason ?? undefined}>
            {research.needed
              ? "When you start, the lead first checks which models are best. It takes a few minutes and happens about once a week."
              : `Best models last checked ${research.researchedAt ? new Date(research.researchedAt).toLocaleDateString() : ""}, on ${research.sites} site${research.sites === 1 ? "" : "s"}. The lead checks again after ${research.reuseDays === 1 ? "a day" : `${research.reuseDays} days`}, or when a new model comes out.`}{" "}
            {!research.needed && (
              <button className="link tiny" onClick={() => props.onPage("Model research.md")}>
                Read it
              </button>
            )}
          </div>
        )}
      </div>
    </section>
  );
  if (!lead) {
    return (
      <section className="chat column what-column">
        <header>
          <b>Lead</b>
        </header>
        {top}
        {what}
        <div className="muted small pad">Starting the lead…</div>
      </section>
    );
  }
  return (
    <div className="column what-column">
      <AgentPanel
        key={lead.id}
        agent={lead}
        title="Lead"
        subtitle={pickLabel(s.lead)}
        actions={
          !showPick && !s.archived && (
            <button className="link muted small nowrap" onClick={() => setPicking(true)} title="Pick another model as the lead">
              Change lead
            </button>
          )
        }
        status={props.status[lead.id] ?? "stopped"}
        walled={props.walls[lead.id]}
        usage={props.usage[lead.id]}
        messages={chat}
        top={top}
        what={what}
        needs={needs.length > 0 && <NeedsYou items={needs} agents={props.agents} onError={props.onError} />}
        trouble={trouble}
        readOnly={s.archived}
        placeholder={fresh ? "Add a message (optional)…" : "Talk with the lead…"}
        hint={
          running
            ? "The lead passes on what each agent needs. It can explain the app too."
            : !fresh
              ? "When it's clear, press Start run. The lead can explain the app too."
              : unsent
                ? "Press Send to lead (no message needed), or Start run to begin."
                : "Fill in the What, then press Send to lead. It may ask a few questions first."
        }
        onSend={async (t) => {
          // The lead reads the saved What, so save what's in the box first.
          if (whatUnsaved && !(await saveWhat())) return false;
          if (fresh && micBusy()) {
            props.onError(FINISH_TALKING);
            return false;
          }
          return sendTo(lead.id, t, props.onError);
        }}
        unsent={unsent}
        sendLabel={fresh ? "Send to lead" : "Send"}
        onStop={() => api.cancelTurn(lead.id).catch((e) => props.onError(String(e)))}
        onSettings={() => props.onEditAgent(lead)}
        onSaveRule={(r) => api.addStandingRule(lead.id, r).catch((e) => props.onError(String(e)))}
      />
    </div>
  );
}

/** One agent the lead gave a part: its part, its model and why, its chat. */
function AgentColumn(props: Common & { agent: Agent; onPage: (p: string) => void }) {
  const { agent, project } = props;
  const [whyOpen, setWhyOpen] = useState(false);
  const isCheck = agent.config.role.id === "final-check";
  const why = agent.config.why;
  const needs = props.pending.filter((m) => m.agentId === agent.id);
  const busy = props.status[agent.id] === "working" || props.status[agent.id] === "starting";
  const top = (
    <div className="part-top">
      <div className="row">
        {why && (
          <button className="link why" onClick={() => setWhyOpen(!whyOpen)} title={why}>
            {whyOpen ? "▾" : "▸"} Why this model
          </button>
        )}
        {!isCheck && (
          <button className="link muted tiny" onClick={() => props.onPage(pagePath(agent))}>
            Its page in Notes
          </button>
        )}
        {isCheck && (
          <button className="link muted tiny" onClick={() => props.onPage("Final check.md")}>
            What it flagged
          </button>
        )}
        <span className="grow" />
        {!project.settings.runActive && !busy && (
          <button
            className="link muted tiny"
            title="Remove this agent. Its page stays in Notes."
            onClick={async () => {
              // Not window.confirm: in the app that returns a promise, so it never waited for the answer.
              try {
                if (await confirm(`Remove ${agent.name}? Its page stays in Notes.`, { okLabel: "Remove" })) await api.deleteAgent(agent.id);
              } catch (e) {
                props.onError(String(e));
              }
            }}
          >
            Remove
          </button>
        )}
      </div>
      {whyOpen && why && <div className="why-text small">{why}</div>}
    </div>
  );
  return (
    <div className={"column" + (isCheck ? " check-column" : "")}>
      <AgentPanel
        agent={agent}
        subtitle={isCheck ? "Final check: flags issues, never sends work back" : (agent.config.part ?? undefined)}
        status={props.status[agent.id] ?? "stopped"}
        walled={props.walls[agent.id]}
        usage={props.usage[agent.id]}
        messages={props.messages.filter((m) => m.agentId === agent.id && !waiting(m))}
        top={top}
        needs={needs.length > 0 && <NeedsYou items={needs} agents={props.agents} onError={props.onError} />}
        readOnly={project.settings.archived}
        onSend={(t) => sendTo(agent.id, t, props.onError)}
        onStop={() => api.cancelTurn(agent.id).catch((e) => props.onError(String(e)))}
        onSettings={() => props.onEditAgent(agent)}
        onSaveRule={(r) => api.addStandingRule(agent.id, r).catch((e) => props.onError(String(e)))}
      />
    </div>
  );
}
