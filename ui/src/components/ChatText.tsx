import { Fragment, type ReactNode } from "react";

/** An agent's reply as tidy text: the bits of Markdown agents write most
 * (bold, code, lists, headings, quotes, tables), built as plain elements, never
 * as HTML. Links show their text only: a click would load the page inside the
 * app's own window. */
export function ChatText({ text, words = PLAIN }: { text: string; words?: Words }) {
  return <div className="chat-text">{blocks(text, words)}</div>;
}

/** What to do with the words themselves: the Notes page has links and search
 * hits in them. `code` gives back what stood in code, where nothing is a link. */
export type Words = { show: (s: string) => ReactNode; code: (s: string) => string };
const PLAIN: Words = { show: (s) => s, code: (s) => s };

const BULLET = /^\s*[-*+•]\s+(.*)$/;
const NUMBER = /^\s*(\d+)[.)]\s+(.*)$/;
const ROW = /^\s*\|.*\|\s*$/;
const RULE = /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/;

function blocks(text: string, w: Words): ReactNode[] {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  const out: ReactNode[] = [];
  let i = 0;
  const k = () => out.length;
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      i++;
      continue;
    }
    const fence = /^\s*(```|~~~)/.exec(line);
    if (fence) {
      const body: string[] = [];
      i++;
      while (i < lines.length && !lines[i].trim().startsWith(fence[1])) body.push(lines[i++]);
      i++;
      out.push(
        <pre key={k()} className="code">
          {w.code(body.join("\n"))}
        </pre>,
      );
      continue;
    }
    const h = /^\s*(#{1,6})\s+(.*)$/.exec(line);
    if (h) {
      out.push(
        <div key={k()} className={"h h" + Math.min(h[1].length, 3)}>
          {inline(h[2].replace(/\s+#+\s*$/, ""), w)}
        </div>,
      );
      i++;
      continue;
    }
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) {
      out.push(<hr key={k()} />);
      i++;
      continue;
    }
    if (ROW.test(line) && i + 1 < lines.length && RULE.test(lines[i + 1])) {
      const cells = (l: string) => l.trim().replace(/^\|/, "").replace(/\|$/, "").split("|").map((c) => c.trim());
      const head = cells(line);
      const rows: string[][] = [];
      i += 2;
      while (i < lines.length && ROW.test(lines[i])) rows.push(cells(lines[i++]));
      out.push(
        <div key={k()} className="table-wrap">
          <table>
            <thead>
              <tr>
                {head.map((c, j) => (
                  <th key={j}>{inline(c, w)}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((r, ri) => (
                <tr key={ri}>
                  {r.map((c, j) => (
                    <td key={j}>{inline(c, w)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>,
      );
      continue;
    }
    if (BULLET.test(line) || NUMBER.test(line)) {
      const ordered = !BULLET.test(line);
      // Indented items nest under the item above them.
      const items: { text: string; sub: { text: string; ordered: boolean }[] }[] = [];
      const start = ordered ? Number(NUMBER.exec(line)![1]) : 1;
      while (i < lines.length) {
        const l = lines[i];
        const m = ordered ? NUMBER.exec(l) : BULLET.exec(l);
        const deep = /^\s{2,}/.test(l);
        const last = items[items.length - 1];
        if (deep && last && (BULLET.test(l) || NUMBER.test(l))) last.sub.push({ text: l.replace(/^\s*([-*+•]|\d+[.)])\s+/, ""), ordered: !BULLET.test(l) });
        else if (m) items.push({ text: ordered ? m[2] : m[1], sub: [] });
        else if (l.trim() && deep && last) {
          const tail = last.sub[last.sub.length - 1] ?? last;
          tail.text += " " + l.trim();
        } else break;
        i++;
      }
      const li = items.map((it, j) => (
        <li key={j}>
          {inline(it.text, w)}
          {it.sub.length > 0 &&
            (() => {
              const sub = it.sub.map((x, si) => <li key={si}>{inline(x.text, w)}</li>);
              return it.sub[0].ordered ? <ol>{sub}</ol> : <ul>{sub}</ul>;
            })()}
        </li>
      ));
      out.push(
        ordered ? (
          <ol key={k()} start={start}>
            {li}
          </ol>
        ) : (
          <ul key={k()}>{li}</ul>
        ),
      );
      continue;
    }
    if (/^\s*>/.test(line)) {
      const quote: string[] = [];
      while (i < lines.length && /^\s*>/.test(lines[i])) quote.push(lines[i++].replace(/^\s*>\s?/, ""));
      out.push(<blockquote key={k()}>{blocks(quote.join("\n"), w)}</blockquote>);
      continue;
    }
    // A paragraph: lines up to a blank line or the start of another block.
    const para: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !(
        para.length &&
        (BULLET.test(lines[i]) ||
          NUMBER.test(lines[i]) ||
          /^\s*(#{1,6}\s|```|~~~|>)/.test(lines[i]) ||
          /^\s*([-*_])(\s*\1){2,}\s*$/.test(lines[i]) ||
          (ROW.test(lines[i]) && i + 1 < lines.length && RULE.test(lines[i + 1])))
      )
    )
      para.push(lines[i++]);
    out.push(
      <p key={k()}>
        {para.map((l, j) => (
          <span key={j}>
            {j > 0 && <br />}
            {inline(l, w)}
          </span>
        ))}
      </p>,
    );
  }
  return out;
}

/** `code`, **bold**, *italic* and [text](link) inside a line. */
export function inline(s: string, w: Words = PLAIN): ReactNode[] {
  const out: ReactNode[] = [];
  // No lookbehind: WebKit before Safari 16.4 (older macOS) can't parse it.
  // A single * or _ only counts at the start or after a non-word character;
  // that character is group 5 and stays as text.
  const re = /(`+)([^`]+?)\1|\*\*([^*]+?)\*\*|__([^_]+?)__|(^|[^\w*_])(?:\*(?!\s)([^*]+?)\*|_(?!\s)([^_]+?)_)(?!\w)|\[([^\]]+)\]\((<[^<>]*>|[^)\s]+)\)/g;
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(s))) {
    if (m.index > last) out.push(<Fragment key={out.length}>{w.show(s.slice(last, m.index))}</Fragment>);
    const key = out.length;
    if (m[2] !== undefined) out.push(<code key={key}>{w.code(m[2])}</code>);
    else if (m[3] !== undefined || m[4] !== undefined) out.push(<strong key={key}>{inline(m[3] ?? m[4], w)}</strong>);
    else if (m[6] !== undefined || m[7] !== undefined) {
      if (m[5]) out.push(m[5]);
      out.push(<em key={out.length}>{w.show(m[6] ?? m[7])}</em>);
    } else
      out.push(
        <span key={key} className="md-link" title={m[9].replace(/^<|>$/g, "")}>
          {w.show(m[8])}
        </span>,
      );
    last = re.lastIndex;
  }
  if (last < s.length) out.push(<Fragment key={out.length}>{w.show(s.slice(last))}</Fragment>);
  return out;
}
