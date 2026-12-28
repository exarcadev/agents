import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { rectScale } from "../zoom";
import { api } from "../api";
import type { Agent, ChatMessage, NoteCard, NotePage } from "../types";
import { STEP_IN_LABELS } from "../types";
import { NeedsYou } from "./NeedsYou";
import { NoteText, marked, when } from "./NoteText";

const COLUMNS = [
  { id: "asked", title: "You asked", empty: "Nothing asked yet." },
  { id: "found", title: "They found", empty: "Nothing found yet." },
  { id: "decided", title: "Decided", empty: "Nothing decided yet." },
  { id: "made", title: "Made", empty: "Nothing made yet." },
] as const;
const place = (c: Card) => COLUMNS.findIndex((x) => x.id === c.column);

/** How many cards a column starts with, and how many "Show more" adds. */
const FEW = 12;
const MORE = 50;
const YOU = "You";
const EVERYONE = "Everyone";

type Card = Omit<NoteCard, "status"> & { status: NoteCard["status"] | "needs"; need?: ChatMessage };

const STATUS = { ready: "Ready", working: "In progress", blocked: "Blocked", needs: "Needs you" };

function Me() {
  return (
    <span className="note-me">
      <svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
        <circle cx="6" cy="3.3" r="2.7" />
        <path d="M.8 12a5.2 5.2 0 0 1 10.4 0z" />
      </svg>
      You
    </span>
  );
}

const By = ({ card }: { card: Card }) => (card.you ? <Me /> : card.by ? <span className="note-name">{card.by}</span> : null);
const Status = ({ card }: { card: Card }) => (card.status ? <span className={"note-status is-" + card.status}>{STATUS[card.status]}</span> : null);

/** Everything you can reach by following `next` from a card. Safe with circles. */
function reach(from: string, next: (id: string) => string[]): Set<string> {
  const seen = new Set<string>();
  const todo = [from];
  while (todo.length) {
    for (const id of next(todo.pop()!)) {
      if (id !== from && !seen.has(id)) {
        seen.add(id);
        todo.push(id);
      }
    }
  }
  return seen;
}

/** A question or approval that waits for you, as a card under Decided. */
function needCard(m: ChatMessage, agents: Agent[], cards: NoteCard[]): Card | null {
  if (m.kind.type !== "permission") return null;
  const by = agents.find((a) => a.id === m.agentId)?.name ?? null;
  const question = m.kind.category === "question";
  const page = cards.find((c) => c.id.startsWith("Agents/") && c.by === by);
  return {
    id: "need:" + m.kind.requestId,
    column: "decided",
    title: question ? m.text : STEP_IN_LABELS[m.kind.category],
    summary: question ? "Waiting for your answer." : m.text,
    by,
    you: false,
    status: "needs",
    key: null,
    from: page ? [page.id] : [],
    at: Date.parse(m.createdAt),
    picture: false,
    file: false,
    need: m,
  };
}

/** The project's story: what you asked, what they found, what was decided and
 * what was made, joined by lines. Reading only. */
export function Notes({
  projectId,
  agents,
  pending,
  tick,
  query,
  onFound,
  selected,
  onSelect,
  onError,
}: {
  projectId: string;
  agents: Agent[];
  /** What waits for you. */
  pending: ChatMessage[];
  /** Goes up when something in the project changed. */
  tick: number;
  query: string;
  onFound: (n: number | null) => void;
  /** undefined: nobody picked yet, so the page picks. null: none. */
  selected: string | null | undefined;
  onSelect: (id: string | null) => void;
  onError: (e: unknown) => void;
}) {
  const [cards, setCards] = useState<NoteCard[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [who, setWho] = useState(EVERYONE);
  const [open, setOpen] = useState([FEW, FEW, FEW, FEW]);
  const [hits, setHits] = useState<{ q: string; ids: Set<string> } | null>(null);
  useEffect(() => {
    let current = true;
    api.listNotes(projectId).then(
      (c) => {
        if (!current) return;
        setCards(c);
        setProblem(null);
      },
      (e) => current && setProblem(String(e)),
    );
    return () => {
      current = false;
    };
  }, [projectId, tick]);

  const all = useMemo<Card[]>(
    () => (cards ? [...pending.map((m) => needCard(m, agents, cards)).filter((c) => c !== null), ...cards] : []),
    [cards, pending, agents],
  );
  const byId = useMemo(() => new Map(all.map((c) => [c.id, c])), [all]);
  const ledTo = useMemo(() => {
    const m = new Map<string, string[]>();
    for (const c of all) for (const f of c.from) m.set(f, [...(m.get(f) ?? []), c.id]);
    return m;
  }, [all]);

  // The search runs in the app itself, over the full text of every note.
  const q = query.trim().toLowerCase();
  useEffect(() => {
    if (!q) {
      setHits(null);
      return;
    }
    let current = true;
    const t = setTimeout(() => {
      api.searchNotes(projectId, q).then((ids) => current && setHits({ q, ids: new Set(ids) }), onError);
    }, 120);
    return () => {
      current = false;
      clearTimeout(t);
    };
  }, [projectId, q, tick, onError]);
  const found = useMemo(() => {
    if (!q || !hits) return null;
    const ids = new Set(hits.ids);
    for (const c of all) if (c.need && [c.title, c.summary, c.by ?? ""].some((s) => s.toLowerCase().includes(q))) ids.add(c.id);
    return ids;
  }, [q, hits, all]);
  const matches = (c: Card) => (who === EVERYONE || (who === YOU ? c.you : c.by === who)) && (!found || found.has(c.id));
  const total = found ? all.filter(matches).length : null;
  useEffect(() => onFound(total), [total, onFound]);
  // Names come from the cards, so someone who has none can't stay picked.
  // What only a search finds adds no name: picking it would show nothing.
  const names = useMemo(() => {
    const story = all.filter((c) => c.column !== "other");
    return [EVERYONE, ...(story.some((c) => c.you) ? [YOU] : []), ...new Set(story.flatMap((c) => (c.by ? [c.by] : [])))];
  }, [all]);
  useEffect(() => {
    if (cards && !names.includes(who)) setWho(EVERYONE);
  }, [cards, names, who]);

  // Until you pick: what waits for you, else the newest decision, else the goal.
  const first = all.find((c) => c.need) ?? all.find((c) => c.column === "decided") ?? all.find((c) => c.id === "goal");
  const wanted = selected === undefined ? (first?.id ?? null) : selected;
  useEffect(() => {
    // Picked once: what you're reading doesn't change when something new comes in.
    if (selected === undefined && first) onSelect(first.id);
  }, [selected, first, onSelect]);
  // A new search opens its first hit, unless the open note is one.
  const lastFound = useRef<string | null>(null);
  useEffect(() => {
    if (!q) lastFound.current = null;
    if (!found || !hits || lastFound.current === hits.q + who) return;
    lastFound.current = hits.q + who;
    field.current?.parentElement?.scrollTo({ top: 0 });
    if (wanted && found.has(wanted)) return;
    const hit = all.filter(matches).sort((a, b) => (place(a) + 9) % 9 - ((place(b) + 9) % 9))[0];
    if (hit) onSelect(hit.id);
  });
  const sel = wanted ? byId.get(wanted) : undefined;
  const back = useMemo(() => (sel ? reach(sel.id, (id) => byId.get(id)?.from ?? []) : new Set<string>()), [sel, byId]);
  const ahead = useMemo(() => (sel ? reach(sel.id, (id) => ledTo.get(id) ?? []) : new Set<string>()), [sel, ledTo]);
  const busy = !!found || who !== EVERYONE;

  // What shows in each column: the newest, plus what waits for you and the
  // picked card's whole story.
  const columns = COLUMNS.map((col, i) => {
    const mine = all.filter((c) => c.column === col.id);
    const pool = busy && mine.length > FEW ? mine.filter(matches) : mine;
    const shown = pool.filter((c, k) => k < open[i] || c.need || c.id === sel?.id || (!busy && (back.has(c.id) || ahead.has(c.id))));
    return { ...col, shown, left: pool.length - shown.length, none: mine.length === 0 };
  });
  const visible = new Set(columns.flatMap((c) => c.shown.map((x) => x.id)));

  const field = useRef<HTMLDivElement>(null);
  const reading = useRef<HTMLElement>(null);
  const lit = (id: string) => !busy && (back.has(id) || ahead.has(id));
  const lines = useLines(field, () => {
    const story = (set: Set<string>, id: string) => id === sel?.id || set.has(id);
    return columns.flatMap((col, ci) =>
      col.shown.flatMap((c) =>
        c.from.flatMap((f) => {
          const from = byId.get(f);
          if (!from || !visible.has(f) || place(from) < 0 || place(from) >= ci) return [];
          return {
            from: f,
            to: c.id,
            across: columns.slice(place(from) + 1, ci).flatMap((x) => x.shown.map((y) => y.id)),
            lit: !busy && !!sel && ((story(back, f) && story(back, c.id)) || (story(ahead, f) && story(ahead, c.id))),
            off: !matches(c) || !matches(from),
          };
        }),
      ),
    );
  }, [all, sel, open, busy, found, who]);

  // Picked from the reading side, a link or another page: bring it into view.
  const pick = useCallback(
    (id: string) => {
      onSelect(id);
      reading.current?.querySelector(".note-text")?.scrollTo({ top: 0 });
    },
    [onSelect],
  );
  useEffect(() => {
    if (!sel) return;
    const el = [...(field.current?.querySelectorAll<HTMLElement>("[data-id]") ?? [])].find((e) => e.dataset.id === sel.id);
    el?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [sel?.id]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || document.querySelector(".modal-backdrop")) return;
      if ((e.target as HTMLElement).closest?.("input, textarea, select")) return;
      onSelect(null);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [onSelect]);

  if (!cards) {
    return <div className="empty">{problem}</div>;
  }
  const others = found ? all.filter((c) => c.column === "other" && matches(c)) : [];
  return (
    <div className="notes">
      <section className="notes-map ex-panel" aria-label="The project's story">
        <div className="notes-who" role="group" aria-label="Whose notes">
          {names.map((n) => (
            <button key={n} className="ex-button" aria-pressed={n === who} onClick={() => setWho(n)}>
              {n === YOU ? <Me /> : n}
            </button>
          ))}
        </div>
        {others.length > 0 && (
          <div className="notes-others">
            <span className="muted">Also in</span>
            {others.map((c) => (
              <button key={c.id} className="note-link" onClick={() => pick(c.id)}>
                {c.title}
              </button>
            ))}
          </div>
        )}
        <div className="notes-sideways">
          <div className="notes-wide" style={{ "--bar": `${lines.bar}px` } as CSSProperties}>
            <div className="notes-heads" aria-hidden="true">
              {COLUMNS.map((c) => (
                <span key={c.id}>{c.title}</span>
              ))}
            </div>
            <div className="notes-scroll">
              <div
                ref={field}
                className={"notes-field" + (sel && !busy ? " picked" : "")}
                onClick={(e) => {
                  if (!(e.target as Element).closest("button")) onSelect(null);
                }}
              >
                <svg aria-hidden="true" width={lines.width} height={lines.height}>
                  {lines.paths.map((l) => (
                    <path key={l.key} d={l.d} className={(l.lit ? "lit" : "") + (l.off ? " off" : "")} />
                  ))}
                </svg>
                {columns.map((col, i) => (
                  <section key={col.id} className="notes-col" aria-label={col.title}>
                    {col.shown.map((c) => (
                      <button
                        key={c.id}
                        data-id={c.id}
                        aria-pressed={c.id === sel?.id}
                        title={c.title}
                        className={
                          "note-card" +
                          (c.you ? " you" : "") +
                          (lit(c.id) ? " lit" : "") +
                          (c.id === sel?.id ? " sel" : "") +
                          (c.need ? " asks" : "") +
                          (matches(c) ? "" : " off")
                        }
                        onClick={() => onSelect(c.id === sel?.id ? null : c.id)}
                      >
                        {c.picture && <Picture projectId={projectId} card={c} />}
                        {c.key && <Figure value={c.key} />}
                        <b>{marked(c.title, query)}</b>
                        <span className="note-say">{marked(c.summary, query)}</span>
                        <span className="note-by">
                          <By card={c} />
                          <Status card={c} />
                        </span>
                      </button>
                    ))}
                    {col.none && <div className="muted small notes-none">{col.empty}</div>}
                    {col.left > 0 && (
                      <button className="ex-button notes-more" onClick={() => setOpen(open.map((n, k) => (k === i ? n + MORE : n)))}>
                        Show {Math.min(col.left, MORE)} more
                      </button>
                    )}
                  </section>
                ))}
              </div>
            </div>
          </div>
        </div>
      </section>
      <section ref={reading} className="notes-read ex-panel" aria-label="The picked note">
        {sel ? (
          <Reading
            key={sel.id}
            projectId={projectId}
            card={sel}
            tick={tick}
            query={query}
            agents={agents}
            builtOn={sel.from.flatMap((id) => byId.get(id) ?? [])}
            ledTo={(ledTo.get(sel.id) ?? []).flatMap((id) => byId.get(id) ?? [])}
            onOpen={pick}
            onError={onError}
          />
        ) : (
          <div className="notes-pick muted">{wanted?.startsWith("need:") ? "That's settled. Pick a note to read it." : wanted ? "Nothing here yet." : all.some((c) => place(c) >= 0) ? "Pick a note to read it." : "Your project's notes show up here as the team works."}</div>
        )}
      </section>
    </div>
  );
}

/** "24" large, or "2 of 9" as a row of dots. */
function Figure({ value }: { value: string }) {
  const m = /^(\d+) of (\d+)$/.exec(value);
  const [n, of] = m ? [Number(m[1]), Number(m[2])] : [0, 0];
  if (!m || of > 12 || of < 1 || n > of) return <span className="note-key">{value}</span>;
  return (
    <span className="note-dots" role="img" aria-label={value}>
      {Array.from({ length: of }, (_, i) => (
        <i key={i} className={i < n ? "on" : ""} />
      ))}
    </span>
  );
}

function Picture({ projectId, card }: { projectId: string; card: Card }) {
  const [src, setSrc] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let current = true;
    api.notePicture(projectId, card.id).then(
      (s) => current && setSrc(s),
      () => current && setFailed(true),
    );
    return () => {
      current = false;
    };
  }, [projectId, card.id, card.at]);
  if (failed) return null;
  return <span className="note-pic">{src && <img src={src} alt="" onError={() => setFailed(true)} />}</span>;
}

function Reading({
  projectId,
  card,
  tick,
  query,
  agents,
  builtOn,
  ledTo,
  onOpen,
  onError,
}: {
  projectId: string;
  card: Card;
  tick: number;
  query: string;
  agents: Agent[];
  builtOn: Card[];
  ledTo: Card[];
  onOpen: (id: string) => void;
  onError: (e: unknown) => void;
}) {
  const [page, setPage] = useState<NotePage | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const need = card.need;
  useEffect(() => {
    if (need) return;
    let current = true;
    api.openNote(projectId, card.id).then(
      (p) => {
        if (!current) return;
        setPage(p);
        setProblem(null);
      },
      (e) => current && setProblem(String(e)),
    );
    return () => {
      current = false;
    };
  }, [projectId, card.id, tick, !need]);
  const show = (reveal: boolean) => api.showNote(projectId, card.id, reveal).catch(onError);
  let text: ReactNode;
  if (need) text = <NeedsYou items={[need]} agents={agents} onError={onError} />;
  else if (problem) text = <p className="muted">{problem}</p>;
  else if (page && !(card.picture && page.text === null)) text = <NoteText page={page} query={query} onOpen={onOpen} />;
  return (
    <>
      <div className="note-text">
        <h1>{marked(card.title, query)}</h1>
        <div className="note-by">
          <By card={card} />
          {card.at !== null && <span>{when(card.at)}</span>}
          <Status card={card} />
        </div>
        {card.picture && <Picture projectId={projectId} card={card} />}
        {text}
        <Hops title="Built on" cards={builtOn} onOpen={onOpen} />
        <Hops title="Led to" cards={ledTo} onOpen={onOpen} />
      </div>
      {card.file && (
        <div className="note-foot">
          {(card.column === "made" || card.id.startsWith("Attachments/")) && (
            <button className="ex-button" onClick={() => show(false)}>
              Open
            </button>
          )}
          <button className="ex-button" onClick={() => show(true)}>
            Show in Finder
          </button>
        </div>
      )}
    </>
  );
}

function Hops({ title, cards, onOpen }: { title: "Built on" | "Led to"; cards: Card[]; onOpen: (id: string) => void }) {
  if (!cards.length) return null;
  return (
    <div className="note-hops">
      <h2>{title}</h2>
      {cards.map((c) => (
        <button key={c.id} onClick={() => onOpen(c.id)} title={c.title}>
          <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d={title === "Led to" ? "M2 7h10M8 3l4 4-4 4" : "M12 7H2M6 3 2 7l4 4"} />
          </svg>
          <span className="note-hop">{c.title}</span>
          <small>
            <By card={c} />
          </small>
        </button>
      ))}
    </div>
  );
}

type Line = { from: string; to: string; across: string[]; lit: boolean; off: boolean };
type Drawn = { width: number; height: number; bar: number; paths: { key: string; d: string; lit: boolean; off: boolean }[] };

/** Works out the lines between the cards on the page, from where the cards
 * really are: again whenever a card or the window changes size. */
function useLines(field: React.RefObject<HTMLDivElement | null>, wanted: () => Line[], deps: unknown[]): Drawn {
  const [drawn, setDrawn] = useState<Drawn>({ width: 0, height: 0, bar: 0, paths: [] });
  const draw = () => {
    const el = field.current;
    if (!el) return;
    // The lines are drawn in the page's own sizes, before any zoom.
    const s = rectScale(el);
    const base = el.getBoundingClientRect();
    const box = new Map<string, { l: number; r: number; m: number; b: number }>();
    for (const c of el.querySelectorAll<HTMLElement>("[data-id]")) {
      const r = c.getBoundingClientRect();
      box.set(c.dataset.id!, { l: (r.left - base.left) / s, r: (r.right - base.left) / s, m: (r.top - base.top + r.height / 2) / s, b: (r.bottom - base.top) / s });
    }
    const lines = wanted();
    const into = new Map<string, number>();
    const count = new Map<string, number>();
    for (const l of lines) count.set(l.to, (count.get(l.to) ?? 0) + 1);
    const paths = lines.flatMap((l) => {
      const a = box.get(l.from);
      const c = box.get(l.to);
      if (!a || !c) return [];
      const k = into.get(l.to) ?? 0;
      into.set(l.to, k + 1);
      // Lines into one card land a little apart, but always on the card.
      const n = count.get(l.to)!;
      const gap = Math.min(12, ((c.b - c.m) * 1.4) / n);
      const y = c.m + (k - (n - 1) / 2) * gap;
      let d: string;
      if (l.across.length) {
        // It passes a column: under that column's cards, not across them.
        const low = Math.max(a.m, 16 + Math.max(...l.across.map((id) => box.get(id)?.b ?? 0)));
        const g = Math.min(38, (c.l - a.r) / 3);
        d = `M${a.r} ${a.m}C${a.r + g * 0.6} ${a.m} ${a.r + g * 0.4} ${low} ${a.r + g} ${low}H${c.l - g}C${c.l - g * 0.4} ${low} ${c.l - g * 0.6} ${y} ${c.l} ${y}`;
      } else {
        const w = (c.l - a.r) / 2;
        d = `M${a.r} ${a.m}C${a.r + w} ${a.m} ${c.l - w} ${y} ${c.l} ${y}`;
      }
      return { key: `${l.from}\n${l.to}`, d, lit: l.lit, off: l.off };
    });
    // The picked story on top.
    paths.sort((a, b) => Number(a.lit) - Number(b.lit));
    const scroll = el.parentElement!;
    setDrawn({ width: el.clientWidth, height: el.clientHeight, bar: scroll.offsetWidth - scroll.clientWidth, paths });
  };
  const latest = useRef(draw);
  latest.current = draw;
  useLayoutEffect(() => latest.current(), deps);
  const ready = !!field.current;
  useEffect(() => {
    const el = field.current;
    if (!el) return;
    const ro = new ResizeObserver(() => latest.current());
    ro.observe(el);
    for (const col of el.querySelectorAll(".notes-col")) ro.observe(col);
    return () => ro.disconnect();
  }, [ready, deps[0]]);
  return drawn;
}
