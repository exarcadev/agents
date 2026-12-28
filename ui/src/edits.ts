import type { ChatMessage } from "./types";

/** An edited message goes to the agent as a new one that starts with this
 * line: it may have read the first one already, so that one can't be taken
 * back. It quotes the first one, since others may have come in between. */
const EDITED = /^Correction: this replaces the owner's earlier message “([^\n]*)”\.\n\n/;

function quote(text: string): string {
  const line = text.replace(/\s+/g, " ").trim();
  return line.length > 100 ? `${line.slice(0, 100).trimEnd()}…` : line;
}

export const asEdit = (text: string, old: string) => `Correction: this replaces the owner's earlier message “${quote(old)}”.\n\n${text}`;

export const isEdit = (m: ChatMessage) => m.kind.type === "user" && EDITED.test(m.text);

/** What you typed, without the line for the agent. */
export const typedText = (m: ChatMessage) => (isEdit(m) ? m.text.replace(EDITED, "") : m.text);

/** Your last message in a chat, if you wrote it there (the app writes one
 * itself when you change the What). */
export function lastTyped(messages: ChatMessage[]): ChatMessage | undefined {
  const last = messages.filter((m) => m.kind.type === "user").at(-1);
  return last?.text.startsWith("The owner changed the What (decision note:") ? undefined : last;
}

/** The messages an edit took the place of. */
export function replacedBy(messages: ChatMessage[]): Set<string> {
  const mine = messages.filter((m) => m.kind.type === "user");
  const gone = new Set<string>();
  mine.forEach((m, i) => {
    const old = m.text.match(EDITED)?.[1];
    if (old === undefined) return;
    const first = mine.slice(0, i).reverse().find((e) => !gone.has(e.id) && quote(typedText(e)) === old);
    if (first) gone.add(first.id);
  });
  return gone;
}

/** The message being edited in an agent's chat, and its text so far. Kept
 * until it's sent, like what you type in the box. */
export interface Editing {
  id: string;
  text: string;
}
const key = (agentId: string) => `exarca-agents.editing.${agentId}`;

export function editingOf(agentId: string): Editing | null {
  try {
    return JSON.parse(localStorage.getItem(key(agentId)) ?? "null");
  } catch {
    return null;
  }
}

export function keepEditing(agentId: string, e: Editing | null) {
  if (e) localStorage.setItem(key(agentId), JSON.stringify(e));
  else localStorage.removeItem(key(agentId));
}
