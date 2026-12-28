import { draftOf, keepDraft } from "../drafts";
import { asEdit, editingOf, keepEditing, lastTyped, replacedBy, typedText, type Editing } from "../edits";
import { composing } from "../keys";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api } from "../api";
import type { Agent, AgentStatus, ChatMessage, Usage } from "../types";
import { wallStopped } from "../types";
import { Message, Step, sameSpeaker } from "./Message";
import { EditBubble } from "./EditBubble";
import { MicButton, appendSpoken, micBusy } from "./MicButton";
import { BILLING_LABELS, billingOf, contextPct, fmtCost, fmtTokenUse, fmtTokens } from "./Usage";
import { UsageRing } from "./UsageRing";

interface Props {
  /** Whether macOS reports the running process as sandboxed. */
  walled?: boolean;
  agent: Agent;
  status: AgentStatus;
  usage?: Usage;
  messages: ChatMessage[];
  /** Resolves to false when the message didn't go through. */
  onSend: (text: string) => Promise<boolean>;
  /** What the Send button (not Enter) sends when the box is empty (the saved What, before the lead has it). */
  unsent?: string;
  /** The Send button's text. */
  sendLabel?: string;
  onStop: () => void;
  onSettings: () => void;
  onSaveRule: (rule: string) => void;
  /** Shown under the header: the part and why (agents), the model picker (the lead). */
  top?: ReactNode;
  /** A card of its own above Activity (the lead's What). */
  what?: ReactNode;
  /** Buttons at the right of the header. */
  actions?: ReactNode;
  /** Cards waiting on you for this agent, at the top of its chat. */
  needs?: ReactNode;
  /** Under the chat, when its last turn failed. `expand` opens a collapsed column. */
  trouble?: (expand: () => void) => ReactNode;
  /** Under the composer. */
  hint?: string;
  placeholder?: string;
  /** A second line under the name (the part). */
  subtitle?: string;
  /** Header title instead of the agent's name ("Lead"). */
  title?: string;
  /** An archived project: no composer. */
  readOnly?: boolean;
}

const STATUS_TEXT: Record<AgentStatus, string> = {
  stopped: "Not started",
  starting: "Starting",
  idle: "Idle",
  working: "Working",
  error: "Error",
};

function words(t: string): Set<string> {
  return new Set(t.toLowerCase().split(/[^a-z0-9]+/).filter((w) => w.length > 2));
}

/** True when two steering messages say mostly the same thing. */
export function similar(a: string, b: string): boolean {
  const x = words(a);
  const y = words(b);
  if (x.size === 0 || y.size === 0) return false;
  let both = 0;
  x.forEach((w) => y.has(w) && both++);
  return both / Math.min(x.size, y.size) >= 0.6;
}

/** A line of Markdown as plain text, for the one-line "Now". */
function plainLine(l: string | undefined): string | undefined {
  if (!l) return undefined;
  const t = l
    .replace(/^\s*(#{1,6}\s+|>\s*|[-*+•]\s+|\d+[.)]\s+)/, "")
    .replace(/\*\*|__|`/g, "")
    .replace(/(^|[^\w*_])[*_]([^*_]+)[*_](?!\w)/g, "$1$2")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/^\||\|$/g, "")
    .trim();
  return t || undefined;
}

/** One agent's column: who it is, then separate cards for the What (the lead
 * only), its activity (steps folded) and its chat with the composer. */
export function AgentPanel({ agent, status, walled, usage, messages, onSend, unsent, sendLabel = "Send", onStop, onSettings, onSaveRule, top, what, actions, needs, trouble, hint, placeholder, subtitle, title, readOnly }: Props) {
  const wall =
    walled === undefined ? null : walled ? (
      <span className="wall-tag small" title="macOS confirms this agent's process runs inside the wall">🔒 Walled in</span>
    ) : (
      <span className="wall-tag off small" title="macOS reports this agent's process is not sandboxed">Not walled</span>
    );
  const [draft, showDraft] = useState(() => draftOf(agent.id) ?? "");
  const setDraft = (next: string | ((d: string) => string)) => {
    const text = typeof next === "function" ? next(draftOf(agent.id) ?? "") : next;
    keepDraft(agent.id, text);
    showDraft(text);
  };
  const [sending, setSending] = useState(false);
  // Your last message, open for changes in its own bubble.
  const [edit, showEdit] = useState(() => editingOf(agent.id));
  const setEdit = (e: Editing | null) => {
    keepEditing(agent.id, e);
    showEdit(e);
  };
  // Not after a restart: the page would take the keyboard for an old edit.
  const pressedEdit = useRef(false);
  const [sendingEdit, setSendingEdit] = useState(false);
  const mine = useMemo(() => lastTyped(messages), [messages]);
  const replaced = useMemo(() => replacedBy(messages), [messages]);
  const edited = readOnly || !edit ? undefined : messages.find((m) => m.id === edit.id);
  const toSend = draft.trim() || (unsent?.trim() ?? "");
  const shown = useRef(agent.id);
  shown.current = agent.id;
  const [showHow, setShowHow] = useState(false);
  const foldKey = `exarca-agents.collapsed.${agent.id}`;
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem(foldKey) === "1");
  const toggle = () =>
    setCollapsed((c) => {
      localStorage.setItem(foldKey, c ? "0" : "1");
      return !c;
    });
  const failed = trouble?.(() => collapsed && toggle());
  // Grows with what you type, up to its limit in the style sheet.
  const box = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    el.style.height = "";
    if (draft) el.style.height = `${el.scrollHeight + el.offsetHeight - el.clientHeight}px`;
  }, [draft, collapsed, readOnly]);
  const [coach, setCoach] = useState<string | null>(null);
  const list = useRef<HTMLDivElement>(null);

  const stopped = wallStopped(status, messages);
  const [retrying, setRetrying] = useState(false);
  const stopCard = stopped && (
    <div className="wall-stop">
      <span>
        <b>Stopped for safety.</b> macOS didn't confirm {agent.name} is walled in, so it wasn't allowed to run.
      </span>
      <button
        className="small"
        disabled={retrying}
        onClick={() => {
          setRetrying(true);
          api
            .retryAgent(agent.id)
            .catch(() => {})
            .finally(() => setRetrying(false));
        }}
      >
        {retrying ? "Retrying…" : "Retry"}
      </button>
    </div>
  );
  const how = useMemo(() => messages.filter((m) => m.kind.type === "toolCall" || m.kind.type === "thought"), [messages]);
  const chat = useMemo(() => messages.filter((m) => m.kind.type !== "toolCall" && m.kind.type !== "thought"), [messages]);
  const lastReply = [...messages].reverse().find((m) => m.kind.type === "agent" || m.kind.type === "toolCall");
  const now =
    status === "working" && lastReply?.kind.type === "toolCall"
      ? lastReply.text
      : (plainLine(
          lastReply?.text
            .replace(/(```|~~~)[\s\S]*?(\1|$)/g, "")
            .split("\n")
            .find((l) => l.trim() && !/^\s*\|?\s*:?-{2,}/.test(l)),
        ) ?? (status === "stopped" ? "Waiting for work" : "Ready"));

  // Scroll the chat itself, not the page: columns sit side by side, and
  // scrollIntoView would also slide the row of columns sideways.
  useEffect(() => {
    const el = list.current;
    // While you edit, the bubble you're typing in stays where it is, unless
    // you just sent something else.
    if (el && (!edited || chat[chat.length - 1]?.kind.type === "user")) el.scrollTop = el.scrollHeight;
  }, [chat.length, chat[chat.length - 1]?.text, showHow, status, !edited]);

  async function send(t: string) {
    if (!t || sending) return;
    // Your spoken words are still on their way to the box.
    if (!draft.trim() && micBusy()) return;
    const to = agent.id;
    const typed = draft;
    const earlier = messages.filter((m) => m.kind.type === "user").map(typedText);
    const repeated = earlier.some((e) => similar(e, t)) && !agent.config.standingRules.some((r) => similar(r, t));
    setCoach(repeated ? t : null);
    setDraft("");
    setSending(true);
    const ok = await onSend(t);
    setSending(false);
    // Not sent (say, an archived project): what you typed comes back.
    // (This panel may show another project's lead by now; leave that one alone.)
    if (!ok && shown.current === to) {
      setCoach(null);
      setDraft((d) => d || typed);
    }
  }

  async function sendEdit() {
    const text = edit?.text.trim();
    if (!edited || !text || sendingEdit) return;
    const old = typedText(edited);
    // Nothing changed: nothing to send.
    if (text === old.trim()) return setEdit(null);
    setSendingEdit(true);
    const ok = await onSend(asEdit(text, old));
    setSendingEdit(false);
    if (ok) setEdit(null);
  }

  // The agent's own helpers (sub-agents), read-only. A helper is done when it
  // hands back (SubagentHandback), fails, or the agent's turn is over.
  const helpers = useMemo(() => {
    const calls = messages.filter((m) => m.kind.type === "toolCall");
    return calls
      .filter((m) => m.kind.type === "toolCall" && m.kind.helper)
      .map((h) => {
        const id = h.kind.type === "toolCall" ? h.kind.toolCallId : "";
        const steps = calls.filter((c) => c.kind.type === "toolCall" && c.kind.parent === id);
        const handedBack = steps.some((c) => c.text === "SubagentHandback" && c.kind.type === "toolCall" && c.kind.status === "completed");
        const failed = h.kind.type === "toolCall" && h.kind.status === "failed";
        const last = [...steps].reverse().find((c) => c.text !== "SubagentHandback");
        const done = handedBack || failed || status !== "working";
        const children = steps.filter((c) => c.text !== "SubagentHandback");
        return { id, title: h.text, steps: children.length, last: last?.text ?? "Starting…", done, failed, children };
      });
  }, [messages, status]);
  // The Activity list: tools and thoughts in order. A helper's own steps sit
  // under it rather than in the main list.
  const steps = useMemo(() => how.filter((m) => !(m.kind.type === "toolCall" && (m.kind.parent || m.text === "SubagentHandback"))), [how]);
  const shownSteps = steps.slice(-40);
  const howList = useRef<HTMLDivElement>(null);
  // Follow new steps, unless you've scrolled up to read earlier ones.
  const howAtEnd = useRef(true);
  useEffect(() => {
    const el = howList.current;
    if (el && howAtEnd.current) el.scrollTop = el.scrollHeight;
  }, [showHow, how.length]);
  const helpersWorking = helpers.filter((h) => !h.done).length;

  if (collapsed) {
    return (
      <section className="chat collapsed" id={`chat-${agent.id}`}>
        <header className="fold" onClick={toggle} title="Click to expand">
          <span className="chev">▸</span>
          <span className={"dot " + status} />
          <b className="nowrap">{title ?? agent.name}</b>
          {wall}
          <span className="muted small nowrap">{status === "stopped" && messages.length > 0 ? "Paused" : STATUS_TEXT[status]}</span>
          <span className="now-text small">
            <span className="muted">Now:</span> {now}
          </span>
          {helpersWorking > 0 && <span className="helper-count small">→ {helpersWorking} helper{helpersWorking === 1 ? "" : "s"}</span>}
        </header>
        {stopCard}
        {needs}
        {failed}
      </section>
    );
  }

  return (
    <section className="chat" id={`chat-${agent.id}`}>
      <header>
        <button className="icon chev" onClick={toggle} title="Collapse" aria-label="Collapse chat">
          ▾
        </button>
        <div className="grow">
          <div className="agent-name">
            <span className={"dot " + status} />{" "}
            {title ? (
              <b>{title}</b>
            ) : (
              <button className="link" onClick={onSettings} title="All settings">
                {agent.name}
              </button>
            )}
            <span className="muted small"> · {status === "stopped" && messages.length > 0 ? "Paused" : STATUS_TEXT[status]}</span>{" "}
            {wall}
          </div>
          {subtitle && <div className="agent-part" title={subtitle}>{subtitle}</div>}
        </div>
        {actions}
      </header>
      {top}
      {stopCard}
      {what}
      <section className={"sect activity" + (showHow ? " open" : "")} aria-label="Activity">
        <button className="how-toggle" onClick={() => setShowHow((v) => !v)} aria-expanded={showHow} title="The tools it used, its thinking, and helpers it started on its own">
          <span className="chev-s">{showHow ? "▾" : "▸"}</span> <span className="sect-title">Activity</span>
          <span className="how-count">
            {steps.length} step{steps.length === 1 ? "" : "s"}
            {helpers.length > 0 && (helpersWorking > 0 ? ` · ${helpersWorking} helper${helpersWorking === 1 ? "" : "s"} working` : ` · ${helpers.length} helper${helpers.length === 1 ? "" : "s"}`)}
          </span>
        </button>
        {/* Only while it works: otherwise this repeats the last chat message. */}
        {(status === "working" || status === "starting") && (
          <div className="now">
            <span className="now-text">
              <span className="muted small">Now:</span> {now}
            </span>
          </div>
        )}
        {showHow && (
          <div
            className="how"
            ref={howList}
            onScroll={(e) => {
              const el = e.currentTarget;
              howAtEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
            }}
          >
            {steps.length > shownSteps.length && (
              <div className="muted tiny">
                {steps.length - shownSteps.length} earlier step{steps.length - shownSteps.length === 1 ? "" : "s"}
              </div>
            )}
            {shownSteps.map((m) => {
              const h = m.kind.type === "toolCall" && m.kind.helper ? helpers.find((x) => x.id === (m.kind.type === "toolCall" ? m.kind.toolCallId : "")) : undefined;
              if (!h) return <Step key={m.id} m={m} live={status === "working"} />;
              return (
                <div className="helper" key={m.id}>
                  <div className="helper-head" title={h.title}>
                    <span className={"dot " + (h.failed ? "error" : h.done ? "idle" : "working")} />
                    <span className="helper-tag">Helper</span>
                    <span className="helper-title">{h.title}</span>
                    <span className="muted tiny nowrap">{h.failed ? "Failed" : h.done ? `Done · ${h.steps} step${h.steps === 1 ? "" : "s"}` : "Working"}</span>
                  </div>
                  {h.children.length > 6 && <div className="muted tiny step-more">{h.children.length - 6} earlier</div>}
                  {h.children.slice(-6).map((c) => (
                    <Step key={c.id} m={c} sub live={!h.done} />
                  ))}
                </div>
              );
            })}
            {steps.length === 0 && <div className="muted small">No steps yet.</div>}
          </div>
        )}
      </section>
      <section className={"sect talk" + (needs ? " asking" : "")} aria-label="Chat">
        <div className="sect-head">
          <span className="sect-title">Chat</span>
          {usage && usage.turns > 0 && <UsageBadge u={usage} agent={agent} />}
        </div>
        {needs}
        <div className="messages" ref={list}>
          {chat.map((m, i) => (
            <Message
              key={m.id}
              m={m}
              agentName={agent.name}
              grouped={sameSpeaker(chat[i - 1], m)}
              replaced={replaced.has(m.id)}
              onEdit={
                !edited && !readOnly && m.id === mine?.id
                  ? () => {
                      pressedEdit.current = true;
                      setEdit({ id: m.id, text: typedText(m) });
                    }
                  : undefined
              }
              editor={
                edit && m.id === edited?.id ? (
                  <EditBubble
                    text={edit.text}
                    busy={sendingEdit}
                    pressed={pressedEdit}
                    onText={(text) => setEdit({ id: m.id, text })}
                    onCancel={() => setEdit(null)}
                    onSend={sendEdit}
                  />
                ) : undefined
              }
            />
          ))}
          {chat.length === 0 && <div className="muted small">No messages yet.</div>}
        </div>
        {failed}
        {coach && (
          <div className="coach">
            <span>You've told {agent.name} this before. Save it to its role so it remembers?</span>
            <div className="row">
              <button
                onClick={() => {
                  onSaveRule(coach);
                  setCoach(null);
                }}
              >
                Save to role
              </button>
              <button className="ghost" onClick={() => setCoach(null)}>
                Not now
              </button>
            </div>
          </div>
        )}
        {!readOnly && <footer>
          <textarea
            ref={box}
            aria-label={`Message ${agent.name}`}
            value={draft}
            placeholder={placeholder ?? `Message ${agent.name}…`}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !composing(e)) {
                e.preventDefault();
                send(draft.trim());
              }
            }}
          />
          <MicButton onText={(t) => setDraft((d) => appendSpoken(d, t))} />
          {status === "working" ? (
            <button className="ghost" onClick={onStop}>
              Stop
            </button>
          ) : (
            <button
              onClick={() => send(toSend)}
              disabled={!toSend || sending}
              title={!toSend ? "Type a message first" : draft.trim() ? undefined : "Send the What to the lead"}
            >
              {sendLabel}
            </button>
          )}
        </footer>}
        {!readOnly && hint !== "" && <div className="composer-hint muted small">{hint ?? `Only ${agent.name} acts on it. The lead sees a copy.`}</div>}
      </section>
    </section>
  );
}

/** Context window, turns and cost for one agent, compact. */
function UsageBadge({ u, agent }: { u: Usage; agent: Agent }) {
  const ctx = contextPct(u);
  const cost = fmtCost(u);
  const tokens = fmtTokenUse(u);
  const title = [
    ctx !== null
      ? `Context: ${fmtTokens(u.contextUsed!)} of ${fmtTokens(u.contextSize!)} tokens`
      : u.contextUsed
        ? `Context: ${fmtTokens(u.contextUsed)} tokens used`
        : null,
    `${u.turnsToday} turns today, ${u.turns} total`,
    tokens ? `Tokens in / out: ${tokens}` : null,
    cost ? `Cost ${cost}: ${BILLING_LABELS[billingOf(agent)]}` : null,
  ]
    .filter(Boolean)
    .join("\n");
  return (
    <div className="usage-badge" title={title}>
      {ctx !== null && (
        <span className="ctx">
          <UsageRing pct={ctx} />
          {ctx}%
        </span>
      )}
      <span>
        {u.turnsToday} turn{u.turnsToday === 1 ? "" : "s"}
      </span>
      {cost && <span>{cost}</span>}
    </div>
  );
}
