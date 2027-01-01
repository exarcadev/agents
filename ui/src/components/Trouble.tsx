import { useEffect, useRef, useState, type ReactNode } from "react";
import { api } from "../api";
import { ready, type Connections, type Kind } from "../connections";
import { composing } from "../keys";
import type { HelpTurn } from "../types";
import { closeBeside, useEscape } from "./backdrop";
import { ChatText } from "./ChatText";
import { ModelPicker } from "./ModelPicker";
import { MicButton, appendSpoken, micBusy } from "./MicButton";

/** What to try, by what it looks like. Works with no AI, project or internet. */
const FIXES: [string, ReactNode[]][] = [
  [
    "An AI says it needs you to sign in",
    [
      <>Under <b>Connections</b>, bottom left, press the button next to that AI. In the window that opens, press <b>Connect</b> or <b>Try again</b>, then sign in on the page it opens.</>,
      <>If no page opens, press <b>Page didn't open? Sign in with Terminal</b> in that window.</>,
      <>If its row already says <b>Ready</b>, there's no button. Open Terminal and run <code>claude auth login</code>, <code>codex login</code> or <code>agy login</code>.</>,
      <>Then send your message once more.</>,
    ],
  ],
  [
    "An AI has hit its usage limit",
    [
      <>Press the button at the top with a plan and a percentage (or <b>Usage</b>) to see which plan is full and when it resets.</>,
      <>To carry on now, use another AI: <b>Change lead</b> for the lead, or click an agent's name to change its model.</>,
      <>A run pauses by itself when a plan passes 90%. Press <b>Start run</b> to carry on, or turn off <b>Pause near a plan limit</b> in ⚙ under Advanced.</>,
    ],
  ],
  [
    "The lead doesn't answer",
    [
      <>If it says <b>Working</b>, it reads your message after its current step. <b>Stop</b> ends that step now.</>,
      <>If it shows an error, press <b>Change lead</b>, pick a model from another connected AI, and send your message again.</>,
      <>Still nothing? Quit the app and open it again. Your projects and chats are saved, and a run that was going carries on.</>,
    ],
  ],
  [
    "The run isn't moving",
    [
      <>Look at <b>needs you</b> at the top. The run may be waiting for your answer, or for you to approve the lead's plan.</>,
      <>If a button at the top says <b>Carry on</b>, press it to get the lead going again.</>,
      <>An agent that stopped with an error: open its column to read why.</>,
    ],
  ],
  [
    "The app says this Mac is offline",
    [
      <>Check the Wi-Fi, then send your message again. The line goes away by itself once you're connected.</>,
      <>An AI that runs on this Mac, such as one from Ollama, works without the internet.</>,
    ],
  ],
  [
    "\"Stopped for safety\"",
    [
      <>macOS didn't confirm that the agent is kept inside the project's folder, so the app didn't let it run. Nothing was changed.</>,
      <>Press <b>Retry</b> in its column.</>,
      <>If it happens again, quit the app, open it again, and check that you have the newest version.</>,
    ],
  ],
  [
    "Voice typing hears nothing",
    [
      <>In System Settings, open <b>Privacy & Security</b>, then <b>Microphone</b>, and turn on Exarca Agents.</>,
      <>The first time, let the speech download finish.</>,
    ],
  ],
];

/** The model picked for each plan AI; none means the app picks. */
function savedModels(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem("helpModels") ?? "{}") ?? {};
  } catch {
    return {};
  }
}

/** The chat with Help. Kept by the app, so closing the page loses nothing. */
export function useAskHelp() {
  const [turns, setTurns] = useState<HelpTurn[]>([]);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<{ by: string; why: string } | null>(null);
  const [ai, setAi] = useState(() => localStorage.getItem("helpAi"));
  const pick = (id: string) => {
    localStorage.setItem("helpAi", id);
    setAi(id);
    setFailed(null);
  };
  const [models, setModels] = useState(savedModels);
  const pickModel = (id: string, model: string) => {
    const next = { ...models, [id]: model };
    localStorage.setItem("helpModels", JSON.stringify(next));
    setModels(next);
    setFailed(null);
  };
  const ask = async (to: { id: string; name: string }, projectId: string | null, onScreen: string[]) => {
    const q = draft.trim();
    if (!q || busy) return;
    const history = turns;
    setTurns([...history, { who: "you", text: q }]);
    setDraft("");
    setFailed(null);
    setBusy(true);
    const giveBack = (by: string, why: string) => {
      // No answer: the question goes back in the box, to send again.
      setTurns(history);
      // Anything typed meanwhile stays, under it.
      setDraft((d) => (d.trim() ? `${q}\n${d}` : q));
      setFailed({ by, why });
    };
    try {
      const a = await api.helpAsk(to.id, models[to.id]?.trim() || null, projectId, history, q, onScreen);
      if (a.text) setTurns((t) => [...t, { who: "help", text: a.text!, by: a.by }]);
      else giveBack(a.by, a.failed ?? "");
    } catch (e) {
      giveBack(to.name, String(e));
    } finally {
      setBusy(false);
    }
  };
  return { turns, draft, setDraft, busy, failed, ask, ai, pick, models, pickModel };
}

/** Help > Something Not Working? Written fixes first; under them, Ask Help,
 *  answered by the connected AI you pick, also when the lead can't. */
export function Trouble({ asking, projectId, onScreen, help, connections, onConnect, onClose }: { /** Opened to ask: starts in the box. */ asking: boolean; projectId: string | null; /** The error the window shows now, if any. */ onScreen: string | null; help: ReturnType<typeof useAskHelp>; connections: Connections; onConnect: () => void; onClose: () => void }) {
  useEscape(onClose);
  const { turns, draft, setDraft, busy, failed, ask, ai, pick, models, pickModel } = help;
  // Nothing to pick from until the look at what's connected is done.
  const { found, others, awake, lookAfresh } = connections;
  const plans = (found ?? []).filter(ready).map((d) => ({ id: d.kind as string, name: d.label }));
  const named = (name: string) => (plans.some((p) => p.name === name) ? `${name} (added)` : name);
  const canAnswer = found ? [...plans, ...others.filter((o) => awake[o.id] !== false).map((o) => ({ id: o.id, name: named(o.name) }))] : [];
  const none = !!found && !canAnswer.length;
  // Until you ask or pick, it's the first. From then on it stays yours: when
  // it can't answer, you pick again, and no question goes to another by itself.
  const chosen = ai ? canAnswer.find((a) => a.id === ai) : canAnswer[0];
  // An added AI has the one model it was added with.
  const plan = plans.some((p) => p.id === chosen?.id) ? (chosen!.id as Kind) : null;
  useEffect(() => {
    // It may have been signed out since the last look.
    if (failed) void lookAfresh();
  }, [failed, lookAfresh]);
  const box = useRef<HTMLTextAreaElement>(null);
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!asking) return;
    // Its buttons too, not just the line the cursor is on.
    box.current?.focus({ preventScroll: true });
    end.current?.scrollIntoView({ block: "nearest" });
  }, [asking, none]);
  useEffect(() => {
    if (turns.length || failed) end.current?.scrollIntoView({ block: "nearest" });
  }, [turns.length, busy, failed]);
  const send = () => {
    if (micBusy() || !chosen) return;
    const setup = (found ?? []).flatMap((d) => (!ready(d) && connections.progress[d.kind]?.error ? [`${d.label}: ${connections.progress[d.kind]!.error}`] : []));
    pick(chosen.id);
    void ask(chosen, projectId, [...(onScreen ? [onScreen] : []), ...setup]);
  };
  return (
    <div className="modal-backdrop" {...closeBeside(onClose)}>
      <div className="modal trouble" role="dialog" aria-label="Something not working?" onClick={(e) => e.stopPropagation()}>
        <h2>Something not working?</h2>
        <div className="fixes">
          {FIXES.map(([name, steps]) => (
            <details key={name} name="fixes">
              <summary>{name}</summary>
              <ol>
                {steps.map((s, i) => (
                  <li key={i}>{s}</li>
                ))}
              </ol>
            </details>
          ))}
        </div>
        <section aria-label="Ask Help">
          <h3>Ask Help</h3>
          {none ? (
            <p>
              Help needs a connected AI to answer, and none is ready. Try the fixes above, or connect one.
            </p>
          ) : (
            <p className="muted small">
              Still stuck? The AI you pick answers, even when the lead can't. Only that one gets your question, with this chat and recent error messages with keys and personal details taken out, not your work.
            </p>
          )}
          {turns.length > 0 && (
            <div className="help-log" aria-live="polite">
              {turns.map((t, i) =>
                t.who === "you" ? (
                  <div key={i} className="msg user">
                    <div className="bubble">{t.text}</div>
                  </div>
                ) : (
                  <div key={i} className="msg agent">
                    <div className="who">
                      <span className="who-name">Help{t.by ? ` · ${t.by}` : ""}</span>
                    </div>
                    <ChatText text={t.text} />
                  </div>
                ),
              )}
              {busy && <div className="muted small">Looking into it… You can close this page. The answer will be here.</div>}
            </div>
          )}
          {failed && !none && (
            <div className="help-failed" role="alert">
              <b>{failed.by} couldn't answer.</b> Your question is still in the box. Ask again, or pick another AI or model first.
              {failed.why && <div className="small">{failed.why}</div>}
            </div>
          )}
          {!none && (
            <div className="help-ai">
              <span>Who answers</span>
              <select aria-label="Who answers" value={chosen?.id ?? ""} disabled={busy} onChange={(e) => pick(e.target.value)}>
                {!chosen && <option value="" disabled>{found ? "Pick an AI" : "Checking…"}</option>}
                {canAnswer.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.name}
                  </option>
                ))}
              </select>
              {plan && <ModelPicker key={plan} kind={plan} value={models[plan] ?? ""} onChange={(m) => pickModel(plan, m)} allowDefault defaultName="Automatic" ariaLabel="Model that answers" />}
            </div>
          )}
          {!none && (
            <div className="help-box">
              <textarea
                ref={box}
                rows={2}
                aria-label="Ask Help"
                placeholder="What isn't working?"
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey && !composing(e)) {
                    e.preventDefault();
                    send();
                  }
                }}
              />
              <MicButton onText={(t) => setDraft((d) => appendSpoken(d, t))} />
              <button onClick={send} disabled={busy || !chosen || !draft.trim()}>
                Ask
              </button>
            </div>
          )}
          <div ref={end} />
        </section>
        <div className="row end">
          {(none || failed) && (
            <button className={none ? "" : "ghost"} onClick={onConnect}>
              Connect an AI
            </button>
          )}
          <button className={none ? "ghost" : ""} onClick={onClose}>
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
