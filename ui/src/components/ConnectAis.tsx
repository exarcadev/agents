import { ready, type Connections, type Kind } from "../connections";
import type { ConnectProgress, Detected } from "../types";
import { closeBeside, useEscape } from "./backdrop";

/** What each one needs and where it comes from, in the words its owner would know. */
export const ABOUT: Record<Kind, { name: string; company: string; plan: string; size: string }> = {
  claudeCode: { name: "Claude", company: "Anthropic", plan: "Needs a paid Claude plan.", size: "about 1 GB" },
  codex: { name: "ChatGPT", company: "OpenAI", plan: "Uses your ChatGPT plan.", size: "about 1 GB" },
  antigravity: { name: "Gemini", company: "Google", plan: "Uses your Google account.", size: "about 300 MB" },
  grok: { name: "Grok", company: "SpaceXSI", plan: "Uses your Grok account.", size: "about 700 MB" },
};

/** What pressing Connect will do, said before it's pressed. */
function plan(d: Detected): string {
  const { company, size } = ABOUT[d.kind];
  const gets = [!d.installed && `${d.label} from ${company} (${size})`, d.missing && "Node.js, which it runs on"].filter(Boolean).join(" and ");
  if (d.disconnected && d.installed && !d.missing) return "You disconnected it.";
  if (d.installed && d.signedIn !== false) return `Installs ${gets}.`;
  return gets ? `Installs ${gets}, then opens ${company}'s sign-in page.` : `Opens ${company}'s sign-in page.`;
}

function step(d: Detected, p: ConnectProgress): string {
  switch (p.stage) {
    case "tool":
      return `Installing ${d.label}. This can take a few minutes.`;
    case "node":
      return "Installing Node.js.";
    case "connector":
      return "Getting it ready for this app. This can take a few minutes.";
    case "signIn":
      return `Sign in on the ${ABOUT[d.kind].company} page in your browser, with the account you want to use, then come back here.`;
    case "done":
      return "Checking…";
  }
}

/** Connect your AIs: one button each, from nothing to ready. */
export function ConnectAis({ connections, welcome, onClose }: { connections: Connections; welcome: boolean; onClose: () => void }) {
  const { found, progress, connect, cancel, useTerminal, disconnecting, setDisconnecting } = connections;
  useEscape(disconnecting ? null : onClose);
  const some = !!found?.some(ready);
  const busy = Object.values(progress).some((p) => p?.running);
  return (
    <div className={disconnecting ? "modal-backdrop covered" : "modal-backdrop"} {...closeBeside(onClose)}>
      <div className="modal connect-ais" role="dialog" aria-label="Connect your AIs" onClick={(e) => e.stopPropagation()}>
        <h2>{welcome ? "Welcome. Connect your AIs" : "Connect your AIs"}</h2>
        <p className="muted">Use the plans you already have. One is enough to start.</p>
        {!found && <p className="muted">Looking for the ones you have…</p>}
        <ul>
          {found?.map((d) => {
            const about = ABOUT[d.kind];
            const p = progress[d.kind];
            const ok = ready(d);
            const running = !ok && !!p?.running;
            const failed = !ok && !p?.running && p?.error;
            // Only these two steps have a Terminal way.
            const byHand = p?.stage === "tool" || p?.stage === "signIn";
            return (
              <li key={d.kind}>
                <div className="grow">
                  <b>{about.name}</b> <span className="muted small">{d.label}</span>
                  <div className={"small " + (failed ? "connect-error" : "muted")} role="status">
                    {ok ? "Ready to use." : running ? step(d, p!) : failed ? `${p!.error}.`.replace(/([.!?])\.$/, "$1") : `${about.plan} ${plan(d)}`}
                  </div>
                  {((failed && byHand) || (running && p!.stage === "signIn")) && (
                    <button className="link small by-hand" onClick={() => useTerminal(d.kind, d.installed ? "login" : "install")}>
                      {failed ? "Do this step in Terminal instead" : "Page didn't open? Sign in with Terminal"}
                    </button>
                  )}
                </div>
                {ok ? (
                  <>
                    <span className="connect-ok" aria-label={`${about.name} is connected`}>
                      ✓ Connected
                    </span>
                    <button className="ghost small" aria-label={`Disconnect ${about.name}`} onClick={() => setDisconnecting(d)}>
                      Disconnect
                    </button>
                  </>
                ) : running ? (
                  <>
                    <span className="connect-spin" aria-hidden="true" />
                    <button className="ghost" aria-label={`Stop connecting ${about.name}`} onClick={() => cancel(d.kind)}>
                      Stop
                    </button>
                  </>
                ) : (
                  <button aria-label={`Connect ${about.name}`} onClick={() => connect(d.kind)}>
                    {failed ? "Try again" : "Connect"}
                  </button>
                )}
              </li>
            );
          })}
        </ul>
        <p className="muted small">You sign in on each company's own page. This app never sees your password.</p>
        <div className="row end">
          {busy && <span className="muted small grow">You can close this. It carries on.</span>}
          <button className={some ? "" : "ghost"} onClick={onClose}>
            {some ? "Done" : welcome && !busy ? "Skip for now" : "Close"}
          </button>
        </div>
      </div>
    </div>
  );
}
