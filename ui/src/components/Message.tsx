import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { ChatMessage } from "../types";
import { isEdit, typedText } from "../edits";
import { ChatText } from "./ChatText";

export function clock(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

/** True when two messages come from the same speaker a few minutes apart, so
 * the second needs no name of its own. */
export function sameSpeaker(a: ChatMessage | undefined, b: ChatMessage): boolean {
  if (!a || a.kind.type !== b.kind.type) return false;
  if (a.kind.type === "fromAgent" && b.kind.type === "fromAgent" && a.kind.fromAgentId !== b.kind.fromAgentId) return false;
  return Date.parse(b.createdAt) - Date.parse(a.createdAt) < 5 * 60_000;
}

/** One message in an agent's chat. Your messages sit on the right; the
 * agent's replies read as plain text under its name; messages between agents
 * are cards; status lines from the hub are small and centred. `replaced`: you
 * edited it since; `onEdit` offers that; `editor` takes its place meanwhile. */
export function Message({ m, agentName, grouped, live, replaced, onEdit, editor }: { m: ChatMessage; agentName?: string; grouped?: boolean; live?: boolean; replaced?: boolean; onEdit?: () => void; editor?: ReactNode }) {
  const k = m.kind;
  const at = clock(m.createdAt);
  switch (k.type) {
    case "user":
      if (editor) return <div className={"msg user" + (grouped ? " grouped" : "")}>{editor}</div>;
      return (
        <div className={"msg user" + (grouped ? " grouped" : "") + (replaced ? " replaced" : "")} title={at}>
          <div className="bubble">{typedText(m)}</div>
          {(replaced || isEdit(m) || onEdit) && (
            <div className="muted tiny">
              {replaced ? "Replaced" : isEdit(m) ? "Edited" : ""}
              {onEdit && (
                <button className="link muted tiny" onClick={onEdit} aria-label="Edit your last message">
                  Edit
                </button>
              )}
            </div>
          )}
        </div>
      );
    case "agent":
      return (
        <div className={"msg agent" + (grouped ? " grouped" : "")}>
          {!grouped && <Who name={agentName ?? "Agent"} at={at} />}
          <ChatText text={m.text} />
        </div>
      );
    case "fromAgent":
      return (
        <div className={"msg peer" + (grouped ? " grouped" : "")}>
          <Who name={`From ${k.fromName}`} at={at} />
          <Folded text={m.text} />
        </div>
      );
    case "permission":
      return (
        <div className="msg note" title={at}>
          {k.resolved ? `Approval: ${k.resolved}` : "Waiting for your approval"}
          {m.text ? ` · ${m.text.split("\n")[0]}` : ""}
        </div>
      );
    case "toolCall":
    case "thought":
      return <Step m={m} live={live} />;
    default:
      // Hub status lines (board, system).
      return (
        <div className="msg note" title={at}>
          <span>{m.text}</span>
        </div>
      );
  }
}

function Who({ name, at }: { name: string; at: string }) {
  return (
    <div className="who">
      <span className="who-name">{name}</span>
      {at && <span className="who-time">{at}</span>}
    </div>
  );
}

/** A long message between agents shows its first lines, with Show more. */
function Folded({ text }: { text: string }) {
  const box = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [long, setLong] = useState(false);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el || open) return;
    // Measure again when the column changes width (or folds open again).
    const measure = () => setLong(el.scrollHeight > el.clientHeight + 4);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [text, open]);
  return (
    <>
      <div ref={box} className={"peer-body" + (open ? "" : " folded") + (long ? " long" : "")}>
        <ChatText text={text} />
      </div>
      {(long || open) && (
        <button className="link more" onClick={() => setOpen((o) => !o)}>
          {open ? "Show less" : "Show more"}
        </button>
      )}
    </>
  );
}

/** One line of the agent's working: a tool it used or a thought. `live`:
 * the agent is working, so an unfinished tool gets the glowing ball; otherwise a dash. */
export function Step({ m, sub, live }: { m: ChatMessage; sub?: boolean; live?: boolean }) {
  const k = m.kind;
  if (k.type === "thought") {
    return (
      <div className={"step thought" + (sub ? " sub" : "")} title={m.text}>
        <span className="step-mark">∴</span>
        <span className="step-text">{m.text.replace(/\s+/g, " ").trim()}</span>
      </div>
    );
  }
  const state = k.type === "toolCall" ? k.status : "";
  const mark = state === "completed" ? "✓" : state === "failed" ? "✕" : state === "pending" ? "○" : "";
  return (
    <div className={`step tool ${state}` + (sub ? " sub" : "")} title={`${m.text}\n${state.replace("_", " ")} · ${clock(m.createdAt)}`}>
      <span className="step-mark">{mark || (live ? <span className="spin" /> : "–")}</span>
      <span className="step-text">{m.text}</span>
    </div>
  );
}
