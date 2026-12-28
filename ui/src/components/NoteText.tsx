import type { ReactNode } from "react";
import { ChatText, type Words } from "./ChatText";
import type { NotePage } from "../types";

// Stand-ins for [[links]] while the Markdown is read, so a "|" or "_" in one
// can't be taken for a table or italics. Private characters no note uses.
const OPEN = "\uE000";
const SHUT = "\uE001";
const ENTRY = /^## (\d{4}-\d\d-\d\d \d\d:\d\d) UTC · (.+)$/;

/** "today at 9:41", in the person's own time. */
export function when(ms: number): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  const day = (x: Date) => x.toDateString();
  const yesterday = new Date();
  yesterday.setDate(yesterday.getDate() - 1);
  if (day(d) === day(new Date())) return `today at ${time}`;
  if (day(d) === day(yesterday)) return `yesterday at ${time}`;
  const year = d.getFullYear() === new Date().getFullYear() ? undefined : "numeric";
  return `${d.toLocaleDateString([], { month: "short", day: "numeric", year })} at ${time}`;
}

/** The text with what you searched for marked. */
export function marked(s: string, query: string): ReactNode {
  const q = query.trim().toLowerCase();
  const low = s.toLowerCase();
  // Some letters change length in lower case; then the places don't match.
  if (!q || low.length !== s.length) return s;
  const out: ReactNode[] = [];
  let last = 0;
  for (let i = low.indexOf(q); i >= 0; i = low.indexOf(q, last)) {
    out.push(s.slice(last, i), <mark key={i}>{s.slice(i, i + q.length)}</mark>);
    last = i + q.length;
  }
  return out.length ? [...out, s.slice(last)] : s;
}

/** A note's text. Always plain elements, never HTML. [[Links]] open the other
 * note; one to a note that's gone is plain text. */
export function NoteText({ page, query, onOpen }: { page: NotePage; query: string; onOpen: (id: string) => void }) {
  if (page.text === null) return <p className="muted">Open the file to see what's in it.</p>;
  if (!page.text.trim()) return <p className="muted">Nothing written here yet.</p>;
  if (!page.markdown) return <pre className="note-plain">{marked(page.text, query)}</pre>;

  const goes = new Map(Object.entries(page.links));
  const links: string[] = [];
  const text = page.text
    .replace(/\[\[([^\]\n]+)\]\]/g, (_, inner: string) => OPEN + (links.push(inner) - 1) + SHUT)
    .replace(/^(\s*)- \[x\] /gim, "$1- ✓ ")
    .replace(/^(\s*)- \[ \] /gm, "$1- ○ ");
  const token = new RegExp(`${OPEN}(\\d+)${SHUT}`);
  const words: Words = {
    show: (s) =>
      s.split(new RegExp(`(${OPEN}\\d+${SHUT})`)).map((part, i) => {
        const m = token.exec(part);
        if (!m) return <span key={i}>{marked(part, query)}</span>;
        const [target, label] = (links[Number(m[1])] ?? "").split("|");
        const name = marked(label ?? target.split("/").pop()!.replace(/\.md$/, ""), query);
        const to = goes.get(target);
        return to ? (
          <button key={i} className="note-link" onClick={() => onOpen(to)}>
            {name}
          </button>
        ) : (
          <span key={i}>{name}</span>
        );
      }),
    code: (s) => s.replace(new RegExp(token, "g"), (_, n) => `[[${links[Number(n)] ?? ""}]]`),
  };

  // Each dated entry, under who wrote it and when.
  const parts: { by?: string; at?: number; text: string[] }[] = [{ text: [] }];
  for (const line of text.split("\n")) {
    const m = ENTRY.exec(line);
    if (m) parts.push({ by: m[2], at: Date.parse(m[1].replace(" ", "T") + ":00Z"), text: [] });
    else parts[parts.length - 1].text.push(line);
  }
  const shown = parts.filter((p) => p.by || p.text.join("").trim());
  return (
    <>
      {shown.map((p, i) => (
        <section key={i}>
          {/* A single entry's author and time already stand under the title. */}
          {p.by && shown.length > 1 && (
            <h2 className="note-entry">
              {p.by === "Owner" ? "You" : p.by}, {when(p.at!)}
            </h2>
          )}
          <ChatText text={p.text.join("\n")} words={words} />
        </section>
      ))}
    </>
  );
}
