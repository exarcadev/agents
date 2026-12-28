import { composing } from "../keys";
import { useRef, useSyncExternalStore } from "react";
import { api } from "../api";
import type { Agent, ChatMessage } from "../types";
import { STEP_IN_LABELS } from "../types";

// What you're typing on a card, by request id. Kept outside the card: the same
// one shows on the Team and the Notes page, and either can go away.
const drafts = new Map<string, string>();
const watchers = new Set<() => void>();
const watch = (f: () => void) => {
  watchers.add(f);
  return () => void watchers.delete(f);
};
function useDraft(id: string): [string, (text: string) => void] {
  const text = useSyncExternalStore(watch, () => drafts.get(id) ?? "");
  return [
    text,
    (t) => {
      drafts.set(id, t);
      watchers.forEach((f) => f());
    },
  ];
}

/** Cards for everything waiting on you: the split, questions, stuck agents, risky actions. */
export function NeedsYou({ items, agents, onError }: { items: ChatMessage[]; agents: Agent[]; onError: (e: string) => void }) {
  if (items.length === 0) return null;
  return (
    <div className="needs-grid">
      {items.map((m) => (
        <NeedCard key={m.id} m={m} agent={agents.find((a) => a.id === m.agentId)} onError={onError} />
      ))}
    </div>
  );
}

function NeedCard({ m, agent, onError }: { m: ChatMessage; agent?: Agent; onError: (e: string) => void }) {
  const [answer, setAnswer] = useDraft(m.kind.type === "permission" ? m.kind.requestId : "");
  const sent = useRef(false);
  if (m.kind.type !== "permission") return null;
  const k = m.kind;
  /** Once: a second press would only say it was already answered. */
  const once = (send: () => Promise<void>) => {
    if (sent.current) return;
    sent.current = true;
    send().catch((x) => {
      sent.current = false;
      onError(String(x));
    });
  };
  const reply = () => answer.trim() && once(() => api.answerQuestion(k.requestId, answer.trim()));
  return (
    <div className="need-card">
      <div className="row">
        <span className="need-badge">Needs you</span>
        <span className={"need-kind " + k.category}>{STEP_IN_LABELS[k.category]}</span>
        <span className="muted small">{agent?.name ?? "Team"}</span>
      </div>
      <div className="need-title">{m.text}</div>
      {k.flag && <div className="need-flag">{k.flag}</div>}
      {k.category === "question" ? (
        <div className="row">
          <input
            aria-label="Your answer"
            value={answer}
            placeholder="Your answer…"
            onChange={(e) => setAnswer(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !composing(e)) reply();
            }}
          />
          <button disabled={!answer.trim()} onClick={reply}>
            Answer
          </button>
        </div>
      ) : (
        <div className="row wrap">
          {k.category === "assign" && (
            <input
              aria-label="What to change"
              className="grow"
              value={answer}
              placeholder="What to change (optional)…"
              onChange={(e) => setAnswer(e.target.value)}
            />
          )}
          {k.options.map((o) => (
            <button
              key={o.optionId}
              className={/^reject|^allow_(project|always)/.test(o.kind) ? "ghost" : ""}
              onClick={() => once(() => api.respondPermission(k.requestId, o.optionId, answer.trim() || undefined))}
            >
              {o.name}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
