import type { ModelPick, Provider } from "../types";
import { latestModels, shortName } from "../modelCatalog";
import { MODEL_SUGGESTIONS } from "../types";
import { EffortPicker, ModelPicker } from "./ModelPicker";

type Kind = "claudeCode" | "codex" | "antigravity" | "grok";

const PROVIDERS: { kind: Kind; label: string }[] = [
  { kind: "claudeCode", label: "Claude" },
  { kind: "codex", label: "ChatGPT" },
  { kind: "antigravity", label: "Gemini plan" },
  { kind: "grok", label: "Grok" },
];

/** "Opus 5.5 · high" for a pick, using the model list's own names. */
export function pickLabel(p: ModelPick): string {
  const known = MODEL_SUGGESTIONS[p.provider.kind]?.find((m) => m.id === p.model);
  const name = known ? shortName(known.label) : p.model;
  return [name, p.effort].filter(Boolean).join(" · ");
}

/** Provider, model and effort for one job (the lead, the final check, the report). */
export function PickModel({
  value,
  onChange,
  label,
  chatOnly,
  disabled,
  savesAtOnce,
}: {
  value: ModelPick;
  onChange: (p: ModelPick) => void;
  label: string;
  /** Talk-only jobs (the report) keep chatOnly set. */
  chatOnly?: boolean;
  disabled?: boolean;
  /** onChange saves right away (see ModelPicker). */
  savesAtOnce?: boolean;
}) {
  return (
    <span className="pick-model">
      <select
        aria-label={`${label} provider`}
        disabled={disabled}
        value={value.provider.kind}
        onChange={(e) => {
          const kind = e.target.value as Kind;
          onChange({ provider: { kind } as Provider, model: latestModels(kind)[0]?.id ?? "", effort: "high", chatOnly: chatOnly ? true : null });
        }}
      >
        {PROVIDERS.map((p) => (
          <option key={p.kind} value={p.kind}>
            {p.label}
          </option>
        ))}
      </select>
      <ModelPicker key={value.provider.kind} kind={value.provider.kind} value={value.model} ariaLabel={`${label} model`} savesAtOnce={savesAtOnce} onChange={(model) => onChange({ ...value, model })} />
      <EffortPicker kind={value.provider.kind} value={value.effort ?? ""} onChange={(effort) => onChange({ ...value, effort: effort || null })} />
    </span>
  );
}
