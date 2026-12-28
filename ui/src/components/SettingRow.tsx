import type { ReactNode } from "react";

/** One setting: its name, one short line and one control, always in that
 * order. What belongs under it (a list, a text) comes as `children`. */
export function SettingRow({ name, line, warn, control, children }: { name: string; line?: ReactNode; warn?: boolean; control?: ReactNode; children?: ReactNode }) {
  return (
    <div className="setting-row">
      <div className="row">
        <div className="grow">
          <div className="setting-name">{name}</div>
          {line && <div className={"small " + (warn ? "warn-text" : "muted")}>{line}</div>}
        </div>
        {control}
      </div>
      {children}
    </div>
  );
}

export function Switch({ name, line, on, onChange }: { name: string; line?: ReactNode; on: boolean; onChange: (on: boolean) => void }) {
  return <SettingRow name={name} line={line} control={<button className="ex-switch" role="switch" aria-checked={on} aria-label={name} onClick={() => onChange(!on)} />} />;
}

/** Folders or rules you added, each with a × to take it off. */
export function Added({ items, onRemove, label }: { items: string[]; onRemove: (i: number) => void; label: string }) {
  return items.map((text, i) => (
    <div className="row done-row" key={text + i}>
      <span className="grow small">{text}</span>
      <button className="icon" aria-label={`${label}: ${text}`} onClick={() => onRemove(i)}>
        ×
      </button>
    </div>
  ));
}
