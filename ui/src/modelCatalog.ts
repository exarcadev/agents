import { api } from "./api";
import { MODEL_SUGGESTIONS, type ModelChoice, type Provider } from "./types";

/** Replace the built-in model lists with what each CLI lists today, so new
 * versions show up without an app update. Returns the auto-upgrade setting. */
export function applyCatalog(catalog: Record<string, { id: string; label: string }[]>) {
  for (const [kind, list] of Object.entries(catalog)) {
    if (list.length) MODEL_SUGGESTIONS[kind as Provider["kind"]] = list;
  }
}

export async function loadCatalog(): Promise<boolean> {
  const [catalog, auto] = await api.modelCatalog();
  applyCatalog(catalog);
  return auto;
}

export async function refreshCatalog(): Promise<void> {
  applyCatalog(await api.refreshModels());
}

/** "Opus 5.6" from "Opus 5.6 · best for everyday complex work". */
export function shortName(label: string): string {
  return label.split(" · ")[0]!;
}

const TRIAL = ["preview", "beta", "alpha", "experimental", "exp", "rc"];

/** "Claude Opus 5.6 (Thinking) · best for…" is version 5.6 of "opus". */
function familyOf(kind: Provider["kind"], m: ModelChoice) {
  const name = shortName(m.label).replace(/\(.*?\)|\[.*?\]/g, "");
  const words = (/\d/.test(name) ? name : m.id.replace(/\[.*?\]/g, "")).toLowerCase().split(/[\s_-]+/).filter(Boolean);
  const isNumber = (w: string) => /^\d+(\.\d+)*$/.test(w);
  // A long number is a date (claude-haiku-4-5-20251001).
  const version = words.filter((w) => isNumber(w) && w.length < 6).flatMap((w) => w.split(".").map(Number));
  // Claude Code's short ids ("opus") mean its newest; the label may say which.
  const short = kind === "claudeCode" && !/\d/.test(m.id.replace(/\[.*?\]/g, ""));
  if (short && version.length === 0) version.push(Infinity);
  return { family: words.filter((w) => !isNumber(w) && w !== "claude" && !TRIAL.includes(w)).join(" "), version, short, long: m.id.endsWith("[1m]"), trial: words.some((w) => TRIAL.includes(w)) };
}

function compare(a: number[], b: number[]) {
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const [x, y] = [a[i] ?? 0, b[i] ?? 0];
    if (x !== y) return x < y ? -1 : 1;
  }
  return 0;
}

/** The listed name for a model saved under another id: claude-fable-5-2 is "fable" while that's Fable 5.2. */
export function listedAs(kind: Provider["kind"], id: string): string | undefined {
  const a = familyOf(kind, { id, label: id });
  if (a.version.length === 0) return undefined;
  return MODEL_SUGGESTIONS[kind]?.find((m) => {
    const b = familyOf(kind, m);
    return b.family === a.family && b.trial === a.trial && compare(b.version, a.version) === 0;
  })?.id;
}

/** Only the newest version of each family (Opus, Sonnet, gpt-astra…) a tool
 * lists, plus `picked`, so a model already in use stays as it is. A preview
 * shows only while it's ahead of the finished version. */
export function latestModels(kind: Provider["kind"], picked?: string): ModelChoice[] {
  const all = (MODEL_SUGGESTIONS[kind] ?? []).map((m) => ({ m, ...familyOf(kind, m) }));
  const hides = (b: (typeof all)[number], a: (typeof all)[number]) => {
    if (b.family !== a.family || (b.trial && !a.trial)) return false;
    const c = compare(b.version, a.version);
    // The same version twice: the finished one, and Claude Code's short id, stay.
    return c > 0 || (c === 0 && ((a.trial && !b.trial) || (b.short && !a.short && a.long === b.long)));
  };
  return all.filter((a) => a.m.id === picked || !all.some((b) => hides(b, a))).map((a) => a.m);
}
