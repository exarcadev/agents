import { useEffect, useRef, useState } from "react";
import { composing } from "../keys";
import { latestModels, listedAs, shortName } from "../modelCatalog";
import { EFFORT_LEVELS, MODEL_SUGGESTIONS, type Provider } from "../types";

const OTHER = "__other__";
const DEFAULT = "__default__";

/** Older saved ids, mapped to what the agents list today. */
function normalize(kind: Provider["kind"], model: string): string {
  if (kind === "claudeCode") {
    const m: Record<string, string> = {
      "claude-fable-5-2": "claude-fable-5-2[1m]",
      "claude-opus-5-5": "opus",
      "claude-opus-5-6": "opus",
      "claude-sonnet-5-5": "sonnet",
      "claude-sonnet-5-6": "sonnet",
      "claude-haiku-5-5": "haiku",
    };
    return m[model] ?? model;
  }
  return model;
}

/** The name as it fits the closed box. Mac WebKit has no "…" of its own there. */
function faceName(label: string): string {
  const name = shortName(label);
  return name.length <= 20 ? name : name.slice(0, 20).replace(/\s+(\([^)]*|\S*)$/, "") + "…";
}

/**
 * A real dropdown of each provider's newest models, plus "Other…" for any id.
 * <datalist> was used before, but the macOS webview only shows it while you
 * type a matching prefix, so a filled-in field looked locked.
 */
export function ModelPicker(props: {
  kind: Provider["kind"];
  value: string;
  onChange: (model: string) => void;
  allowDefault?: boolean;
  /** What no model is called, where it isn't the agent's own default. */
  defaultName?: string;
  ariaLabel?: string;
  /** onChange saves right away: a typed id goes through when you press Enter
   * or leave the box, not letter by letter. */
  savesAtOnce?: boolean;
}) {
  const { kind, onChange, allowDefault, defaultName = "Agent's default", ariaLabel, savesAtOnce } = props;
  const listed = MODEL_SUGGESTIONS[kind]?.some((m) => m.id === props.value);
  // The tools' own lists load after the first paint, so an id that is new to
  // the built-in list turns into a known one then.
  const [other, setOther] = useState(false);
  const [draft, setDraft] = useState<string | null>(null);
  // The typed id on its way to being saved; what you typed stays until it's back.
  const sent = useRef<string | null>(null);
  useEffect(() => {
    if (sent.current === null || sent.current !== props.value) return;
    sent.current = null;
    setDraft(null);
    setOther(false);
  }, [props.value]);
  // What you type under "Other…" stays as typed.
  const value = listed || other ? props.value : (listedAs(kind, props.value) ?? normalize(kind, props.value));
  const options = latestModels(kind, value);
  const known = options.some((o) => o.id === value) || (allowDefault && value === "");
  const custom = other || !known;

  if (options.length === 0) {
    return <input aria-label={ariaLabel ?? "Model"} value={value} onChange={(e) => onChange(e.target.value)} />;
  }

  const finish = () => {
    const id = draft?.trim();
    if (!id || id === props.value) return setDraft(null);
    sent.current = id;
    onChange(id);
  };

  const selected = custom ? OTHER : value === "" && allowDefault ? DEFAULT : value;
  const picked = options.find((o) => o.id === selected);
  return (
    <span className="model-picker">
      <span className="model-box">
        <select
          aria-label={ariaLabel ?? "Model"}
          value={selected}
          onChange={(e) => {
            const v = e.target.value;
            sent.current = null;
            setDraft(null);
            if (v === OTHER) {
              setOther(true);
            } else {
              setOther(false);
              onChange(v === DEFAULT ? "" : v);
            }
          }}
        >
          {allowDefault && <option value={DEFAULT}>{defaultName}</option>}
          {options.map((m) => (
            <option key={m.id} value={m.id}>
              {m.label}
            </option>
          ))}
          <option value={OTHER}>Other…</option>
        </select>
        {/* What you see while it's closed. A dropdown shows the picked option's
            own words, too long for the box, so the real one is see-through and
            lies over this one, which holds only the name. */}
        <select className="model-face" aria-hidden tabIndex={-1}>
          <option>{picked ? faceName(picked.label) : selected === OTHER ? "Other…" : defaultName}</option>
        </select>
      </span>
      {custom && (
        <input
          aria-label="Custom model id"
          placeholder={props.defaultName ? `model id, or ${defaultName.toLowerCase()}` : "model id"}
          value={draft ?? value}
          // Typing past a listed id must not close the box.
          onChange={(e) => {
            setOther(true);
            if (savesAtOnce) setDraft(e.target.value);
            else onChange(e.target.value);
          }}
          onKeyDown={(e) => e.key === "Enter" && !composing(e) && finish()}
          // Still the active element: only the window lost focus, say to copy an id elsewhere.
          onBlur={(e) => e.target !== document.activeElement && draft?.trim() !== sent.current && finish()}
          onFocus={(e) => other && draft === null && e.target.select()}
          autoFocus={other}
        />
      )}
    </span>
  );
}

/** Thinking effort, for agents that offer it. Empty means the model's default. */
export function EffortPicker(props: { kind: Provider["kind"]; value: string; onChange: (effort: string) => void }) {
  const levels = EFFORT_LEVELS[props.kind];
  if (!levels) return null;
  return (
    <select aria-label="Effort" className="effort-picker" value={props.value} onChange={(e) => props.onChange(e.target.value)}>
      <option value="">Effort: default</option>
      {levels.map((l) => (
        <option key={l} value={l}>
          Effort: {l}
        </option>
      ))}
    </select>
  );
}
