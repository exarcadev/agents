import { closeBeside, useEscape } from "./backdrop";
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { Agent, PlanLimits, Usage } from "../types";
import { PROVIDER_LABELS } from "../types";

export function fmtTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(n >= 10_000 ? 0 : 1)}k`;
  return String(n);
}

export function fmtCost(u: Pick<Usage, "cost" | "currency">): string | null {
  if (!u.cost) return null;
  return u.currency && u.currency !== "USD" ? `${u.cost.toFixed(2)} ${u.currency}` : `$${u.cost.toFixed(2)}`;
}

/** Who pays for an agent's use, from how it's connected. */
export type Billing = "plan" | "local" | "free" | "billed" | "unknown";

const LOCAL_URL = /^https?:\/\/(localhost|127\.|0\.0\.0\.0|\[::1\]|10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|[^/:]+\.local\b)/i;

export function billingOf(a: Agent): Billing {
  const p = a.config.provider;
  switch (p.kind) {
    case "claudeCode":
    case "codex":
    case "antigravity":
    case "grok":
      return "plan";
    case "openAiCompatible":
      if (LOCAL_URL.test(p.baseUrl)) return "local";
      if ((a.config.model ?? "").endsWith(":free")) return "free";
      return p.apiKeyEnv ? "billed" : "unknown";
    default:
      return "unknown";
  }
}

export const BILLING_LABELS: Record<Billing, string> = {
  plan: "API-equivalent, not billed (your plan)",
  local: "Runs on this computer, free",
  free: "Free model",
  billed: "Billed by the provider",
  unknown: "As the agent reports it",
};

/** Tokens in and out, or the single total some agents report. */
export function fmtTokenUse(u?: Usage): string | null {
  if (!u) return null;
  if (u.inputTokens + u.outputTokens > 0) return `${fmtTokens(u.inputTokens)} / ${fmtTokens(u.outputTokens)}`;
  if (u.unsplitTokens > 0) return `${fmtTokens(u.unsplitTokens)} total`;
  return null;
}

export function contextPct(u?: Usage): number | null {
  if (!u?.contextUsed || !u.contextSize) return null;
  return Math.min(100, Math.round((u.contextUsed / u.contextSize) * 100));
}

function resetsIn(at: number): string {
  const mins = Math.max(0, Math.round((at * 1000 - Date.now()) / 60000));
  if (mins < 60) return `resets in ${mins}m`;
  if (mins < 48 * 60) return `resets in ${Math.floor(mins / 60)}h ${mins % 60}m`;
  return `resets in ${Math.round(mins / 1440)} days`;
}

function level(p: number): string {
  return p >= 90 ? "high" : p >= 70 ? "mid" : "low";
}

function Bar({ pct }: { pct: number }) {
  return (
    <div className="bar" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)}>
      <div className={"bar-fill " + level(pct)} style={{ width: Math.round(pct) === 0 ? 0 : `${Math.max(2, pct)}%` }} />
    </div>
  );
}

/** The header's at-a-glance pill: the tightest plan limit we know of. */
export function UsagePill({ plans, onOpen }: { plans: PlanLimits[]; onOpen: () => void }) {
  const tightest = plans
    .flatMap((p) => p.windows.map((w) => ({ p, w })))
    .sort((a, b) => b.w.usedPercent - a.w.usedPercent)[0];
  return (
    <button className="usage-pill" onClick={onOpen} title="Usage of your agents and plans">
      {tightest ? (
        <>
          <span className="muted">{tightest.p.label.split(" ·")[0]}</span> {tightest.w.name}{" "}
          <b className={"lvl-" + level(tightest.w.usedPercent)}>{Math.round(tightest.w.usedPercent)}%</b>
        </>
      ) : (
        "Usage"
      )}
    </button>
  );
}

function PlanCard({ p, onError }: { p: PlanLimits; onError: (e: string) => void }) {
  return (
    <div className="plan">
      <div className="row between">
        <b>{p.label}</b>
        {p.planType && <span className="pill">{p.planType}</span>}
      </div>
      {p.windows.map((w) => (
        <div className="limit" key={w.name}>
          <div className="row between small">
            <span>{w.name} limit</span>
            <span>
              <b>{Math.round(w.usedPercent)}%</b>{" "}
              <span className="muted">
                used ({100 - Math.round(w.usedPercent)}% left){w.resetsAt ? ` · ${resetsIn(w.resetsAt)}` : ""}
              </span>
            </span>
          </div>
          <Bar pct={w.usedPercent} />
        </div>
      ))}
      {p.asOf && (
        <div className="muted tiny">
          {p.provider === "codex" ? "As of your last Codex turn," : "Checked"} {new Date(p.asOf).toLocaleString()}
        </div>
      )}
      {p.note && <div className="muted small">{p.note}</div>}
      {p.checkUrl && (
        <button className="link small" onClick={() => api.openUsagePage(p.provider).catch((e) => onError(String(e)))}>
          Check plan usage ↗
        </button>
      )}
    </div>
  );
}

/** One plan at a time: swipe sideways on the trackpad, use the arrows or
 * dots, or press ← and →. */
function PlanCarousel({ plans, onError }: { plans: PlanLimits[]; onError: (e: string) => void }) {
  const area = useRef<HTMLDivElement>(null);
  // The plan shown, by provider, so a plan joining the list doesn't swap it.
  const [shown, setShown] = useState<string | null>(null);
  const at = Math.max(0, plans.findIndex((p) => p.provider === shown));

  // Wraps around both ways: left from the first plan goes to the last. A
  // wrap jumps straight there instead of sliding back across every card.
  const [jump, setJump] = useState(false);
  const go = (i: number) => {
    const to = ((i % plans.length) + plans.length) % plans.length;
    setJump(plans.length > 2 && to !== i);
    if (plans[to]) setShown(plans[to].provider);
  };

  // A sideways trackpad swipe anywhere in the Usage panel moves one plan.
  // After a swipe counts, the rest of it, and the "momentum" events macOS
  // sends as it fades over a second or so, are ignored. A new swipe counts
  // even while that momentum is still fading: it goes the other way, or,
  // once the momentum has faded to half its peak, its deltas grow twice in
  // a row instead of shrinking.
  // (Kept in a ref, so re-renders mid-swipe don't restart it.)
  const swipe = useRef({
    travel: 0,
    used: false,
    dir: 0,
    lockUntil: 0,
    peak: 0,
    low: 0,
    prev: 0,
    rises: 0,
    idle: undefined as ReturnType<typeof setTimeout> | undefined,
  });
  useEffect(() => {
    const t = area.current?.closest<HTMLElement>(".usage-modal") ?? area.current;
    if (!t) return;
    const g = swipe.current;
    const onWheel = (e: WheelEvent) => {
      if (Math.abs(e.deltaX) <= Math.abs(e.deltaY)) return;
      e.preventDefault();
      clearTimeout(g.idle);
      g.idle = setTimeout(() => {
        g.travel = 0;
        g.used = false;
      }, 200);
      const abs = Math.abs(e.deltaX);
      const now = performance.now();
      if (g.used) {
        const prev = g.prev;
        g.prev = abs;
        if (abs > g.peak && g.low > g.peak / 2) {
          // The same swipe, still speeding up.
          g.peak = abs;
          g.low = abs;
          return;
        }
        g.low = Math.min(g.low, abs);
        const faded = g.low <= g.peak / 2;
        g.rises = faded && abs > prev && abs > Math.max(4, g.low * 1.5) ? g.rises + 1 : 0;
        const reversed = Math.sign(e.deltaX) === -g.dir && abs >= 4;
        if (now < g.lockUntil || !(reversed || g.rises >= 2)) return;
        g.used = false;
        g.travel = 0;
      }
      g.travel += e.deltaX;
      if (Math.abs(g.travel) >= 20) {
        g.used = true;
        g.dir = Math.sign(g.travel);
        g.lockUntil = now + 200;
        g.peak = g.low = g.prev = abs;
        g.rises = 0;
        go(at + g.dir);
      }
    };
    t.addEventListener("wheel", onWheel, { passive: false });
    return () => t.removeEventListener("wheel", onWheel);
  });
  useEffect(() => () => clearTimeout(swipe.current.idle), []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.metaKey || e.altKey || e.ctrlKey || e.shiftKey) return;
      if (e.target instanceof HTMLElement && e.target.closest("input, textarea, select, [contenteditable]")) return;
      if (e.key === "ArrowLeft") go(at - 1);
      else if (e.key === "ArrowRight") go(at + 1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  if (plans.length === 0) return null;
  return (
    <div ref={area}>
      <div className="row between plans-head">
        <h3>Plans</h3>
        {plans.length > 1 && (
          <div className="row plan-nav">
            <button className="chev" onClick={() => go(at - 1)} aria-label="Previous plan" title="Previous plan (←)">
              ‹
            </button>
            <span className="muted small">
              {at + 1} of {plans.length}
            </span>
            <button className="chev" onClick={() => go(at + 1)} aria-label="Next plan" title="Next plan (→)">
              ›
            </button>
          </div>
        )}
      </div>
      <div className="plans">
        <div
          className="plans-track"
          style={{ transform: `translateX(-${at * 100}%)`, transition: jump ? "none" : undefined }}
        >
          {plans.map((p, i) => (
            // Hidden cards are inert, so tabbing can't scroll one into view.
            <div className="plan-slot" key={p.provider} inert={i !== at}>
              <PlanCard p={p} onError={onError} />
            </div>
          ))}
        </div>
      </div>
      {plans.length > 1 && (
        <div className="plan-dots" role="tablist" aria-label="Plans">
          {plans.map((p, i) => (
            <button
              key={p.provider}
              role="tab"
              aria-selected={i === at}
              className={i === at ? "on" : ""}
              onClick={() => go(i)}
              title={p.label}
              aria-label={p.label}
            />
          ))}
        </div>
      )}
    </div>
  );
}

/** Usage at a glance: plan limits, then this project's agents. */
export function UsagePanel({
  plans,
  usage,
  agents,
  onClose,
  onRefresh,
  onError,
}: {
  plans: PlanLimits[];
  usage: Record<string, Usage>;
  /** The open project's agents; null while no project is open. */
  agents: Agent[] | null;
  onClose: () => void;
  /** Read plan limits and this project's usage again, skipping the cache. */
  onRefresh: () => Promise<void>;
  onError: (e: string) => void;
}) {
  useEscape(onClose);
  const [refreshing, setRefreshing] = useState(false);
  const modal = useRef<HTMLDivElement>(null);
  // Focus the panel as it opens, so the arrow keys work without a click
  // first, and hand focus back as it closes.
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    modal.current?.focus({ preventScroll: true });
    return () => before?.focus?.({ preventScroll: true });
  }, []);
  const refresh = () => {
    if (refreshing) return;
    setRefreshing(true);
    onRefresh()
      .catch((e) => onError(String(e)))
      .finally(() => setRefreshing(false));
  };
  const rows = (agents ?? []).map((a) => ({ a, u: usage[a.id], billing: billingOf(a) }));
  const total = rows.reduce(
    (t, { u, billing }) => {
      const usd = u?.currency && u.currency !== "USD" ? 0 : (u?.cost ?? 0);
      return {
        turns: t.turns + (u?.turns ?? 0),
        today: t.today + (u?.turnsToday ?? 0),
        input: t.input + (u?.inputTokens ?? 0),
        output: t.output + (u?.outputTokens ?? 0),
        unsplit: t.unsplit + (u?.unsplitTokens ?? 0),
        planCost: t.planCost + (billing === "plan" ? usd : 0),
        otherCost: t.otherCost + (billing === "plan" ? 0 : usd),
      };
    },
    { turns: 0, today: 0, input: 0, output: 0, unsplit: 0, planCost: 0, otherCost: 0 },
  );
  const hasPlanAgents = rows.some((r) => r.billing === "plan");
  return (
    <div className="modal-backdrop" {...closeBeside(onClose)}>
      <div
        className="modal usage-modal"
        ref={modal}
        tabIndex={-1}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="row between">
          <div className="row usage-title">
            <h2>Usage</h2>
            <button
              className={"refresh-btn" + (refreshing ? " spinning" : "")}
              onClick={refresh}
              disabled={refreshing}
              aria-label="Refresh usage"
              title="Refresh usage"
            >
              ↻
            </button>
          </div>
          <button className="ghost" onClick={onClose}>
            Close
          </button>
        </div>

        <PlanCarousel plans={plans} onError={onError} />

        <h3 className="top-gap">This project</h3>
        {agents ? (
          <>
            <table className="usage-table">
              <thead>
                <tr>
                  <th>Agent</th>
                  <th>Turns</th>
                  <th>Tokens in / out</th>
                  <th>Context</th>
                  <th>Cost</th>
                </tr>
              </thead>
              <tbody>
                {rows.map(({ a, u, billing }) => {
                  const ctx = contextPct(u);
                  const cost = u ? fmtCost(u) : null;
                  const tokens = fmtTokenUse(u);
                  return (
                    <tr key={a.id}>
                      <td>
                        {a.name}
                        <div className="muted tiny">
                          {PROVIDER_LABELS[a.config.provider.kind].split(" (")[0]}
                          {a.config.model ? ` · ${a.config.model}` : ""}
                        </div>
                      </td>
                      <td>
                        {u?.turnsToday ?? 0} today
                        <div className="muted tiny">{u?.turns ?? 0} total</div>
                      </td>
                      <td>{tokens ?? <span className="muted">not reported</span>}</td>
                      <td className="ctx-cell">
                        {ctx === null ? (
                          u?.contextUsed ? (
                            <span title="This agent doesn't report its context window size.">{fmtTokens(u.contextUsed)} used</span>
                          ) : (
                            <span className="muted">–</span>
                          )
                        ) : (
                          <>
                            <Bar pct={ctx} />
                            <div className="muted tiny">
                              {fmtTokens(u!.contextUsed!)} of {fmtTokens(u!.contextSize!)}
                            </div>
                          </>
                        )}
                      </td>
                      <td>
                        {cost ?? <span className="muted">{billing === "local" || billing === "free" ? "Free" : "–"}</span>}
                        <div className="muted tiny">{BILLING_LABELS[billing]}</div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
              <tfoot>
                <tr>
                  <td>All agents</td>
                  <td>
                    {total.today} today
                    <div className="muted tiny">{total.turns} total</div>
                  </td>
                  <td>
                    {total.input + total.output > 0 ? `${fmtTokens(total.input)} / ${fmtTokens(total.output)}` : total.unsplit ? "" : "–"}
                    {total.unsplit > 0 && <div className={total.input + total.output > 0 ? "muted tiny" : ""}>+{fmtTokens(total.unsplit)} total</div>}
                  </td>
                  <td />
                  <td>
                    {total.otherCost ? `$${total.otherCost.toFixed(2)}` : total.planCost ? "" : "–"}
                    {total.otherCost > 0 && <div className="muted tiny">may be billed</div>}
                    {total.planCost > 0 && (
                      <div className={total.otherCost ? "muted tiny" : ""}>
                        ${total.planCost.toFixed(2)}
                        <span className="muted tiny"> on plans, not billed</span>
                      </div>
                    )}
                  </td>
                </tr>
              </tfoot>
            </table>
            <p className="muted tiny">
              Counted by this app from what each agent reports; "–" means the agent doesn't report it.
              {hasPlanAgents &&
                " Agents on a plan (Claude Code, Codex, Antigravity, Grok Build) show the API-equivalent price, which isn't billed: their use counts toward the plan's limits, the same as using the apps directly."}
              {rows.some((r) => r.billing === "billed" || r.billing === "unknown") &&
                " Agents connected with an API key are billed by that provider, as it reports."}
            </p>
          </>
        ) : (
          <p className="muted small">Open a project to see what each of its agents used.</p>
        )}
      </div>
    </div>
  );
}
