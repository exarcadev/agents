import { closeBeside, useEscape } from "./backdrop";
import { type ReactNode } from "react";

const STEPS: [string, ReactNode][] = [
  ["Connect an AI", "Under Connections, bottom left. One is enough: Claude, ChatGPT, Gemini or Grok, with the plan you already have."],
  ["Make a project", "Click + New project (later a + beside Projects), then give it a name and a folder. The agents work in that folder."],
  ["Say what you want", "Write it in the What box, pick a lead model and press Send to lead. The lead asks when something isn't clear."],
  ["Start the run", "The lead splits the work and gives each part to the model that fits it. You see that plan first and can approve or change it."],
  ["Watch and answer", <>The line under the top bar is lit while agents work. <b>Needs you</b> lights up when one has a question or asks before something risky. Said something wrong? Press <b>Edit</b> under your last message, and the agent gets it as a correction.</>],
  ["Read the story", <><b>Notes</b> at the top shows what you asked, what they found, what was decided and what was made. Click a card to read it and see what it was built on.</>],
  ["Get the result", "Finished files are in the project's output folder. A final check lists anything wrong with them. The lead picks the best model for that check, and you see which one in the plan you approve. Your lead model writes the report. Want another AI for either, or one left out? Just tell the lead."],
  ["Add more model scores", <>Optional. The lead already looks up scores to pick models. A free key from Artificial Analysis adds their scores too. In <b>Settings</b> (the gear, top right), go to Model scores and press <b>Get a free key</b>. Their website opens. Copy your key, paste it back in Settings and press <b>Save key</b>.</>],
  ["Get help", <>Not sure what a card means or what to press? Ask in the lead's chat, any time. Asking never starts or changes a run. If the lead can't answer, press <b>Ask Help</b>, bottom left, and pick an AI to ask.</>],
];

/** Help > Quick Guide. */
export function Guide({ onClose }: { onClose: () => void }) {
  useEscape(onClose);
  return (
    <div className="modal-backdrop" {...closeBeside(onClose)}>
      <div className="modal guide" role="dialog" aria-label="Quick Guide" onClick={(e) => e.stopPropagation()}>
        <h2>Quick Guide</h2>
        <ol>
          {STEPS.map(([name, text]) => (
            <li key={name}>
              <b>{name}.</b> {text}
            </li>
          ))}
        </ol>
        <div className="row end">
          <button onClick={onClose}>Done</button>
        </div>
      </div>
    </div>
  );
}
