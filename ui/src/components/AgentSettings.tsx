import { composing } from "../keys";
import { closeBeside, useEscape } from "./backdrop";
import { EffortPicker, ModelPicker } from "./ModelPicker";
import { useState } from "react";
import type { Agent, AgentConfig, Provider, Role, TrustLevel } from "../types";
import { PROVIDER_LABELS } from "../types";

interface Props {
  agent: Agent | null;
  /** Starting values for a new agent, e.g. from "Add" on a detected tool. */
  preset?: { name?: string; kind?: Provider["kind"] };
  roles: Role[];
  onClose: () => void;
  onSave: (name: string, config: AgentConfig) => void;
  onDelete?: () => void;
}

/** New agents start on an explicit model, never "default". */
const DEFAULT_MODEL: Partial<Record<Provider["kind"], string>> = {
  claudeCode: "opus",
  codex: "gpt-6.3-astra",
  antigravity: "gemini-4-neon",
  grok: "grok-4.7",
};

/** New agents work in the project; ones you added only read it. */
const startsAs = (kind: Provider["kind"]): TrustLevel => (kind === "customAcp" || kind === "openAiCompatible" ? "low" : "high");

/** Add or edit an agent: provider, model, role and what it may do. */
export function AgentSettings({ agent, preset, roles, onClose, onSave, onDelete }: Props) {
  const [provider, setProvider] = useState<Provider>(agent?.config.provider ?? ({ kind: preset?.kind ?? "claudeCode" } as Provider));
  const [model, setModel] = useState(agent?.config.model ?? DEFAULT_MODEL[preset?.kind ?? "claudeCode"] ?? "");
  const [effort, setEffort] = useState(agent?.config.effort ?? (agent ? "" : "high"));
  const [chatOnly, setChatOnly] = useState(agent?.config.chatOnly ?? false);
  const [role, setRole] = useState<Role>(agent?.config.role ?? roles.find((r) => r.id === "worker") ?? roles[0] ?? { id: "custom", name: "Custom", prompt: "" });
  const [trust, setTrust] = useState<TrustLevel>(agent?.config.trust ?? startsAs(preset?.kind ?? "claudeCode"));
  const [team, setTeam] = useState(agent?.config.canMessageTeam ?? true);
  const [rules, setRules] = useState<string[]>(agent?.config.standingRules ?? []);
  const [newRule, setNewRule] = useState("");

  useEscape(onClose);

  function pickProvider(kind: Provider["kind"]) {
    const p: Provider =
      kind === "customAcp"
        ? { kind, command: "", args: [] }
        : kind === "openAiCompatible"
          ? { kind, baseUrl: "http://localhost:11434/v1", apiKeyEnv: null }
          : { kind };
    setProvider(p);
    setModel(DEFAULT_MODEL[kind] ?? "");
    setEffort(DEFAULT_MODEL[kind] ? "high" : "");
    if (!agent) setTrust(startsAs(kind));
  }

  function save() {
    // The hub names agents after their model and effort ("Opus 5.5 · max").
    onSave("", {
      provider,
      model: model.trim() || null,
      effort: effort || null,
      chatOnly: provider.kind === "claudeCode" && chatOnly,
      role,
      trust,
      canMessageTeam: team,
      part: agent?.config.part ?? null,
      why: agent?.config.why ?? null,
      standingRules: newRule.trim() ? [...rules, newRule.trim()] : rules,
    });
  }

  return (
    <div className="modal-backdrop" {...closeBeside(onClose)}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h2>{agent ? `Settings: ${agent.name}` : "Add agent"}</h2>
        {agent && <p className="muted small">Saving restarts this agent's session with the new settings.</p>}

        <label>
          Provider
          <select value={provider.kind} onChange={(e) => pickProvider(e.target.value as Provider["kind"])}>
            {/* The lead needs the app's tools, which only the plans' agents get. */}
            {Object.entries(PROVIDER_LABELS).filter(([k]) => role.id !== "lead" || (k !== "customAcp" && k !== "openAiCompatible")).map(([k, label]) => (
              <option key={k} value={k}>
                {label}
              </option>
            ))}
          </select>
        </label>

        {provider.kind === "customAcp" && (
          <label>
            Command (an agent that speaks ACP)
            <input
              value={[provider.command, ...provider.args].join(" ")}
              onChange={(e) => {
                const [command = "", ...args] = e.target.value.split(" ");
                setProvider({ kind: "customAcp", command, args });
              }}
              placeholder="e.g. opencode acp"
            />
          </label>
        )}

        {provider.kind === "openAiCompatible" && (
          <>
            <label>
              Base URL
              <input
                value={provider.baseUrl}
                onChange={(e) => setProvider({ ...provider, baseUrl: e.target.value })}
                placeholder="http://localhost:11434/v1 (Ollama) or https://openrouter.ai/api/v1"
              />
            </label>
            <label>
              API key environment variable (optional; keys are never stored)
              <input
                value={provider.apiKeyEnv ?? ""}
                onChange={(e) => setProvider({ ...provider, apiKeyEnv: e.target.value || null })}
                placeholder="OPENROUTER_API_KEY"
              />
            </label>
          </>
        )}

        <label>
          Model {provider.kind !== "openAiCompatible" && <span className="muted">(blank = the agent's default)</span>}
          <ModelPicker key={provider.kind} kind={provider.kind} value={model} onChange={setModel} />
          <EffortPicker kind={provider.kind} value={effort} onChange={setEffort} />
        </label>
        {provider.kind === "claudeCode" && (
          <label className="check">
            <input type="checkbox" checked={chatOnly} onChange={(e) => setChatOnly(e.target.checked)} />
            Chat only: no tools, files or team messaging. Uses about 1k tokens a turn instead of 40k+. Good for
            thinking and review roles.
          </label>
        )}

        <label>
          Role
          <select
            value={roles.some((r) => r.id === role.id) ? role.id : "custom"}
            onChange={(e) => {
              const r = roles.find((x) => x.id === e.target.value);
              setRole(r ?? { id: "custom", name: "Custom", prompt: role.prompt });
            }}
          >
            {roles.map((r) => (
              <option key={r.id} value={r.id}>
                {r.name}
              </option>
            ))}
            <option value="custom">Custom…</option>
          </select>
        </label>
        <label>
          Role instructions
          <textarea
            rows={5}
            value={role.prompt}
            onChange={(e) => setRole({ ...role, id: "custom", name: role.id === "custom" ? role.name : `${role.name} (edited)`, prompt: e.target.value })}
          />
        </label>

        <div className="field-label">Standing rules (steering you saved, sent with every turn)</div>
        {rules.map((r, i) => (
          <div className="row done-row" key={i}>
            <span className="grow">{r}</span>
            <button className="icon" aria-label="Remove rule" onClick={() => setRules(rules.filter((_, j) => j !== i))}>
              ×
            </button>
          </div>
        ))}
        <input
          value={newRule}
          placeholder="Add a standing rule…"
          onChange={(e) => setNewRule(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && newRule.trim() && !composing(e)) {
              setRules([...rules, newRule.trim()]);
              setNewRule("");
            }
          }}
        />

        <label className="top-gap">
          What it may do
          <select value={trust} onChange={(e) => setTrust(e.target.value as TrustLevel)}>
            <option value="high">Work in the project</option>
            <option value="low">Only read</option>
          </select>
        </label>

        {/* On by default. Shown only where it was turned off, to turn it back on. */}
        {agent?.config.canMessageTeam === false && (
          <label className="row">
            <input type="checkbox" checked={team} onChange={(e) => setTeam(e.target.checked)} /> Can use the app's tools (reports, notes)
          </label>
        )}

        <div className="row end">
          {onDelete && (
            <button className="danger" onClick={onDelete}>
              Remove agent
            </button>
          )}
          <span className="spacer" />
          <button className="ghost" onClick={onClose}>
            Cancel
          </button>
          <button onClick={save}>{agent ? "Save" : "Add agent"}</button>
        </div>
      </div>
    </div>
  );
}
