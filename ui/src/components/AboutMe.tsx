import { useEffect, useState } from "react";
import { api } from "../api";

/** The owner's "About me" note: read first by every agent in every project.
 * Kept in the app's local data, not in any project or in the app's code. */
export function AboutMe({ onError }: { onError: (e: string) => void }) {
  const [text, setText] = useState("");
  const [saved, setSaved] = useState("");
  const [path, setPath] = useState("");
  useEffect(() => {
    api
      .aboutMe()
      .then(([t, p]) => {
        setText(t);
        setSaved(t);
        setPath(p);
      })
      .catch((e) => onError(String(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return (
    <>
      <textarea className="about-me" aria-label="About me" rows={12} value={text} onChange={(e) => setText(e.target.value)} />
      <div className="row">
        <button
          className="ghost small"
          disabled={text === saved}
          onClick={() =>
            api
              .setAboutMe(text)
              .then(() => setSaved(text))
              .catch((e) => onError(String(e)))
          }
        >
          {text === saved ? "Saved" : "Save About me"}
        </button>
        <button className="ghost small" title={path} onClick={() => api.showAboutMe().catch((e) => onError(String(e)))}>
          Show in Finder
        </button>
      </div>
    </>
  );
}
