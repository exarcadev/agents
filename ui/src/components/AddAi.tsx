import { closeBeside, useEscape } from "./backdrop";
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { confirm } from "@tauri-apps/plugin-dialog";
import { api } from "../api";
import type { OtherAi, Provider } from "../types";

type FoundAgent = Awaited<ReturnType<typeof api.foundAgents>>[number];

interface Kind {
  id: string;
  label: string;
  /** An address (chat only); none for a command that starts an agent. */
  url?: string;
  key?: "needed" | "optional";
  /** A program on this Mac that has to be open, and where to get it. */
  site?: string;
}

const OLLAMA: Kind = { id: "ollama", label: "Ollama", url: "http://localhost:11434/v1", site: "ollama.com" };
const LM_STUDIO: Kind = { id: "lmstudio", label: "LM Studio", url: "http://localhost:1234/v1", site: "lmstudio.ai" };
const OPENROUTER: Kind = { id: "openrouter", label: "OpenRouter", url: "https://openrouter.ai/api/v1", key: "needed" };
const SERVICE: Kind = { id: "url", label: "Another service", url: "", key: "optional" };
const AGENT: Kind = { id: "acp", label: "Another agent" };
const ON_THIS_MAC = [OLLAMA, LM_STUDIO];

/** The ways in: a program the app starts, or an address it sends text to. */
type Door = "agent" | "key" | "local";
const DOORS: { id: Door; label: string; hint: string }[] = [
  { id: "agent", label: "Connect an agent", hint: "One that's installed on this Mac. It can read your project" },
  { id: "key", label: "Use an API key", hint: "OpenRouter or another service. Chat only: it can't open your files" },
  { id: "local", label: "Use a free model on this Mac", hint: "From Ollama or LM Studio. Chat only: it can't open your files" },
];

/** "a 'b c' d" -> ["a", "b c", "d"], so a path may hold spaces. */
function splitCommand(s: string): string[] {
  return [...s.matchAll(/"([^"]*)"|'([^']*)'|(\S+)/g)].map((m) => m[1] ?? m[2] ?? m[3] ?? "");
}
const joinCommand = (parts: string[]) => parts.map((p) => (/\s/.test(p) ? `"${p}"` : p)).join(" ");

function kindOf(ai: OtherAi): Kind {
  const p = ai.provider;
  if (p.kind === "customAcp") return AGENT;
  return [OLLAMA, LM_STUDIO, OPENROUTER].find((k) => p.kind === "openAiCompatible" && k.url === p.baseUrl) ?? SERVICE;
}

/** Add, change or remove an AI next to the three plans. Adding tests it first. */
export function AddAi({ ai, leave = "Next", onClose, onSaved }: { ai: OtherAi | null; /** Leaves the first page without adding one. */ leave?: string; onClose: () => void; onSaved: (list: OtherAi[]) => void }) {
  const [id] = useState(() => ai?.id ?? crypto.randomUUID());
  const [door, setDoor] = useState<Door | null>(null);
  const [kind, setKind] = useState<Kind | null>(ai ? kindOf(ai) : null);
  /** Tested agents installed on this Mac, once looked for. */
  const [agents, setAgents] = useState<FoundAgent[] | null>(null);
  /** What Ollama and LM Studio offer, once looked for. */
  const [local, setLocal] = useState<{ kind: Kind; models: string[] }[] | null>(null);
  const [url, setUrl] = useState(ai?.provider.kind === "openAiCompatible" ? ai.provider.baseUrl : "");
  const [command, setCommand] = useState(ai?.provider.kind === "customAcp" ? joinCommand([ai.provider.command, ...ai.provider.args]) : "");
  const [key, setKey] = useState("");
  const [model, setModel] = useState(ai?.model ?? "");
  const [name, setName] = useState(ai?.name ?? "");
  const [goodFor, setGoodFor] = useState(ai?.goodFor ?? "");
  const [models, setModels] = useState<string[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  /** The one whose test failed: it can still be added. */
  const [failedTest, setFailedTest] = useState<OtherAi | null>(null);
  const [ownAddress, setOwnAddress] = useState(false);

  useEscape(() => !busy && onClose());

  const isUrl = kind?.url !== undefined;
  const typedKey = key.trim() || null;

  /** The two on this Mac: say what to do, not what went wrong at an address. */
  const plain = (e: unknown, k: Kind | null, address: string) =>
    k?.site && address === k.url && /nothing is answering/i.test(String(e)) ? `${k.label} isn't open on this Mac. Open it, or get it free at ${k.site}, then try again.` : String(e);

  function findModels(address: string, k = kind) {
    setModels(null);
    setProblem(null);
    setBusy("Looking for models…");
    api
      .endpointModels(address, typedKey, ai?.id ?? null)
      .then((list) => {
        setModels(list);
        if (list.length === 0) setProblem(`${k?.site ? k.label : "It"} is running, but has no models yet. Download one in it, then try again.`);
        else if (!model && list.length === 1) setModel(list[0]!);
      })
      .catch((e) => setProblem(plain(e, k, address)))
      .finally(() => setBusy(null));
  }

  /** Ask both programs at once; one that isn't open is no problem. */
  async function findLocal() {
    setProblem(null);
    setBusy("Looking for Ollama and LM Studio…");
    const tried = await Promise.all(ON_THIS_MAC.map((k) => api.endpointModels(k.url!, null, null).then((models) => ({ kind: k, models }), () => null)));
    const open = tried.filter((t) => t !== null);
    setLocal(open);
    const all = open.flatMap((o) => o.models.map((m) => ({ kind: o.kind, model: m })));
    if (!open.length) setProblem("Neither Ollama nor LM Studio is open on this Mac. Open one, or get it free at ollama.com or lmstudio.ai, then try again.");
    else if (!all.length) setProblem(`${open[0]!.kind.label} is open, but has no models yet. Download one in it, then try again.`);
    else if (all.length === 1) pickLocal(all[0]!.kind, all[0]!.model);
    setBusy(null);
  }

  function pickLocal(k: Kind, m: string) {
    setKind(k);
    setUrl(k.url!);
    setModel(m);
  }

  function pickService(k: Kind) {
    setKind(k);
    setUrl(k.url ?? "");
    setModels(null);
    setModel("");
    setProblem(null);
    setFailedTest(null);
  }

  function enter(d: Door) {
    setDoor(d);
    if (d === "key") pickService(OPENROUTER);
    else if (d === "local") {
      setKind(OLLAMA);
      findLocal();
    } else {
      setKind(AGENT);
      api.foundAgents().then((a) => setAgents(a ?? [])).catch(() => setAgents([]));
    }
  }

  function back() {
    setDoor(null);
    setKind(null);
    setProblem(null);
    setFailedTest(null);
    setModels(null);
    setLocal(null);
    setUrl("");
    setCommand("");
    setModel("");
    setKey("");
    setName("");
    setGoodFor("");
  }

  useEffect(() => {
    if (ai?.provider.kind === "openAiCompatible") findModels(ai.provider.baseUrl);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  function built(): OtherAi {
    const [cmd = "", ...args] = splitCommand(command);
    const provider: Provider = isUrl
      ? { kind: "openAiCompatible", baseUrl: url.trim(), apiKeyEnv: ai?.provider.kind === "openAiCompatible" ? (ai.provider.apiKeyEnv ?? null) : null }
      : { kind: "customAcp", command: cmd, args };
    const fallback = [model.trim().split("/").pop(), kind && kind !== SERVICE && kind !== AGENT ? kind.label : isUrl ? "" : cmd.split("/").pop()].filter(Boolean).join(" · ");
    return { id, name: name.trim() || fallback, provider, model: model.trim(), goodFor: goodFor.trim(), hasKey: false };
  }

  /** One you connect as it is: its own program holds its sign-in and model. */
  const asAi = (a: FoundAgent): OtherAi => ({ id, name: a.name, provider: { kind: "customAcp", command: a.command, args: a.args }, model: "", goodFor: "", hasKey: false });

  async function save(test: boolean, one = built()) {
    setProblem(null);
    setFailedTest(null);
    try {
      if (test) {
        setBusy(`Asking ${one.name || "it"} one short question to test it…`);
        try {
          await api.testOtherAi(one, typedKey);
        } catch (e) {
          // Without its program, adding it anyway wouldn't help.
          if (!String(e).includes("wasn't found on this Mac")) setFailedTest(one);
          throw e;
        }
      }
      onSaved(await api.saveOtherAi(one, typedKey));
    } catch (e) {
      setProblem(plain(e, kind, url.trim()));
    } finally {
      setBusy(null);
    }
  }

  const ready = isUrl ? url.trim() && model.trim() && (kind?.key !== "needed" || typedKey || ai?.hasKey) : command.trim();

  return createPortal(
    <div className="modal-backdrop" {...closeBeside(() => !busy && onClose())}>
      <div className="modal" role="dialog" aria-label={ai ? `Change ${ai.name}` : "Add an AI"} onClick={(e) => e.stopPropagation()}>
        <h2>{ai ? ai.name : <>Add an AI <span className="muted">(optional)</span></>}</h2>
        {!kind ? (
          <>
            <p className="muted small">Only if you want more than Claude, ChatGPT and Gemini. Once you add one, the lead can give it parts in any project. It can't change your files unless you allow it in a project's ⚙ (Advanced, Agents).</p>
            <div className="ai-kinds">
              {DOORS.map((d) => (
                <button key={d.id} onClick={() => enter(d.id)}>
                  {d.label}
                  <span className="hint">{d.hint}</span>
                </button>
              ))}
            </div>
          </>
        ) : (
          <>
            {door && <h3>{DOORS.find((d) => d.id === door)!.label}</h3>}
            {door === "agent" && (
              <>
                <p className="muted small">Sign in with the agent's own program first. Connect starts it once, to ask it one short question.</p>
                {agents?.map((a) => (
                  <div className="row found-agent" key={a.name}>
                    <div className="grow">
                      <div className="setting-name">{a.name}</div>
                      <div className="muted small">{a.name === "OpenCode" ? "Uses the model picked in OpenCode. If none is, it may use a free online one, and what it reads then leaves this Mac." : "Installed on this Mac."}</div>
                    </div>
                    <button aria-label={`Connect ${a.name}`} disabled={!!busy} onClick={() => save(true, asAi(a))}>
                      Connect
                    </button>
                  </div>
                ))}
              </>
            )}
            {door === "key" && (
              <label>
                Service
                <select value={kind.id} disabled={!!busy} onChange={(e) => pickService(e.target.value === "url" ? SERVICE : OPENROUTER)}>
                  <option value="openrouter">OpenRouter (hundreds of models, some free)</option>
                  <option value="url">Another service</option>
                </select>
              </label>
            )}
            {isUrl && (kind.id === "url" || ownAddress) && (
              <label>
                Address
                <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://…/v1" autoFocus={!ai || ownAddress} />
                {door === "key" && <span className="hint">The service's help pages call it the OpenAI-compatible address, or base URL.</span>}
              </label>
            )}
            {!isUrl && (
              <label>
                {agents?.length ? "Or the command that starts another agent" : "Command that starts it"}
                <input value={command} onChange={(e) => setCommand(e.target.value)} placeholder="e.g. opencode acp" />
                {door && <span className="hint">Tested with OpenCode and Grok Build. Other agents that support ACP may work too: look for "ACP" in the agent's help pages to find its command.</span>}
              </label>
            )}
            {isUrl && (kind.key || ai?.hasKey) && (
              <label>
                <span>
                  Key {kind.key === "optional" && <span className="muted">(if it needs one)</span>}
                </span>
                <input
                  type="password"
                  autoComplete="off"
                  value={key}
                  onChange={(e) => setKey(e.target.value)}
                  placeholder={ai?.hasKey ? "Saved in the Keychain. Type a new one to replace it" : "Paste its key"}
                />
                <span className="hint">Kept in this Mac's Keychain, never in a project, and sent only to this address.</span>
              </label>
            )}
            {door === "local" ? (
              <label>
                Model
                <select
                  value={model && `${kind.id} ${model}`}
                  disabled={!local?.some((l) => l.models.length)}
                  onChange={(e) => {
                    const [k, ...m] = e.target.value.split(" ");
                    pickLocal(ON_THIS_MAC.find((o) => o.id === k) ?? OLLAMA, m.join(" "));
                  }}
                >
                  <option value="">{busy && !local ? "Looking for models…" : local?.some((l) => l.models.length) ? "Pick a model…" : "No models found yet"}</option>
                  {local?.map((l) => (
                    <optgroup key={l.kind.id} label={l.kind.label}>
                      {l.models.map((m) => (
                        <option key={m} value={`${l.kind.id} ${m}`}>
                          {m}
                        </option>
                      ))}
                    </optgroup>
                  ))}
                </select>
              </label>
            ) : (!door || isUrl) && <label>
              <span>
                Model {!isUrl && <span className="muted">(blank = the agent's default)</span>}
              </span>
              {models && models.length > 0 ? (
                <select value={model} onChange={(e) => setModel(e.target.value)}>
                  <option value="">Pick a model…</option>
                  {model && !models.includes(model) && <option value={model}>{model}</option>}
                  {models.map((m) => (
                    <option key={m} value={m}>
                      {m}
                    </option>
                  ))}
                </select>
              ) : kind.site && !ownAddress ? (
                <select value={model} disabled>
                  <option value={model}>{model || (busy ? "Looking for its models…" : "No models found yet")}</option>
                </select>
              ) : (
                <input value={model} onChange={(e) => setModel(e.target.value)} placeholder={isUrl ? "Model name" : ""} />
              )}
            </label>}
            {door === "local" && local && !local.some((l) => l.models.length) && (
              <div className="row under-model">
                <button className="ghost small" disabled={!!busy} onClick={findLocal}>
                  Try again
                </button>
              </div>
            )}
            {door !== "local" && isUrl && (!models?.length || (ai && kind.id !== "url" && !ownAddress)) && (
              <div className="row under-model">
                {!models?.length && (
                  <button className="ghost small" disabled={!!busy || !url.trim()} onClick={() => findModels(url.trim())}>
                    {kind.site && problem ? "Try again" : "Find its models"}
                  </button>
                )}
                {ai && kind.id !== "url" && !ownAddress && (
                  <button className="link small" onClick={() => setOwnAddress(true)}>
                    Change address
                  </button>
                )}
              </div>
            )}
            {/* Has a good answer without you, so it's folded away while adding. */}
            <details className="add-more" open={!!ai || undefined}>
              <summary className="muted small">Name and what it's good for (optional)</summary>
            <label>
              <span>
                Name <span className="muted">(what you and the lead call it)</span>
              </span>
              <input value={name} onChange={(e) => setName(e.target.value)} placeholder={built().name || "e.g. Local Qwen"} />
            </label>
            <label>
              <span>
                Good for <span className="muted">(optional, helps the lead choose)</span>
              </span>
              <input value={goodFor} onChange={(e) => setGoodFor(e.target.value)} placeholder="e.g. quick summaries and first drafts" />
            </label>
            </details>
            <p className="muted small">
              {isUrl ? "It can only chat: it can't open or change files. " : "It can read a project but not change it, unless you allow it in the project's ⚙ (Advanced, Agents). "}
              {/opencode/.test(command) && !model.trim() && "With no model set here or in OpenCode, it may use OpenCode's free online one. What it reads then leaves this Mac. "}
              {isUrl && kind.key && "Free online models may train on what you send."}
            </p>
          </>
        )}
        {busy && <p className="muted small" role="status">{busy}</p>}
        {problem && <p className="danger-text small" role="alert">{problem}</p>}
        <div className="row end">
          {ai && (
            <button
              className="danger"
              disabled={!!busy}
              onClick={async () => {
                // Not window.confirm: in the app that returns a promise, so it never waited for the answer.
                try {
                  if (!(await confirm(`Remove ${ai.name}? Agents already using it keep their chats.`, { okLabel: "Remove" }))) return;
                  onSaved(await api.removeOtherAi(ai.id));
                } catch (e) {
                  setProblem(String(e));
                }
              }}
            >
              Remove
            </button>
          )}
          {kind && !ai && (
            <button className="ghost" disabled={!!busy} onClick={back}>
              Back
            </button>
          )}
          <span className="spacer" />
          {/* Nothing is picked yet, so there's nothing to cancel: adding one is optional. */}
          <button className={kind ? "ghost" : ""} disabled={!!busy} onClick={onClose}>
            {kind ? "Cancel" : leave}
          </button>
          {failedTest && (
            <button className="ghost" disabled={!!busy} onClick={() => save(false, failedTest)}>
              {ai ? "Save anyway" : "Add anyway"}
            </button>
          )}
          {kind && (
            <button disabled={!!busy || !ready} onClick={() => save(true)}>
              {ai ? "Save" : "Add"}
            </button>
          )}
        </div>
      </div>
    </div>,
    document.body,
  );
}
