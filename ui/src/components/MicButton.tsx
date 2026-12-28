import { useEffect, useRef, useState } from "react";
import { api, type VoiceStatus } from "../api";

/** Add spoken text to what's already typed, with one space between. */
export function appendSpoken(draft: string, spoken: string): string {
  if (!spoken) return draft;
  if (!draft.trim()) return spoken;
  return draft.replace(/\s*$/, /\n$/.test(draft) ? "\n" : " ") + spoken;
}

/** True from the moment any mic starts until its recording is finished. */
let anyRecording = false;
export const micBusy = () => anyRecording;
/** The Team page is about to be hidden: a mic there stops, and its words land in their box. */
export const finishTeamMic = () => window.dispatchEvent(new Event("finish-team-mic"));
/** The ⌃M press one mic already acted on, so no other mic acts on it too. */
let handledKey: Event | null = null;

type Mode = "idle" | "offer" | "downloading" | "recording" | "working";

/**
 * Tap to talk, tap again to stop: the words are added to the text box.
 * Speech is turned into text on this Mac (Whisper), never sent anywhere.
 */
export function MicButton({ onText, className = "" }: { onText: (text: string) => void; className?: string }) {
  const [mode, setMode] = useState<Mode>("idle");
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [level, setLevel] = useState(0);
  const mounted = useRef(true);
  useEffect(() => () => {
    mounted.current = false;
  }, []);

  // While downloading, follow the progress until the model is ready.
  useEffect(() => {
    if (mode !== "downloading") return;
    const t = setInterval(async () => {
      const s = await api.voiceStatus();
      if (!mounted.current) return;
      setStatus(s);
      if (s.ready) setMode("idle");
      else if (!s.downloading) {
        setError(s.error ?? "The download stopped. Try again.");
        setMode("offer");
      }
    }, 500);
    return () => clearInterval(t);
  }, [mode]);

  // While recording: a live loudness ring, and Esc cancels.
  useEffect(() => {
    if (mode !== "recording") return;
    const t = setInterval(() => api.voiceLevel().then((l) => mounted.current && setLevel(l)), 90);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        api.voiceCancel().finally(() => (anyRecording = false));
        setMode("idle");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      clearInterval(t);
      window.removeEventListener("keydown", onKey);
      setLevel(0);
    };
  }, [mode]);

  // Errors fade on their own.
  useEffect(() => {
    if (!error || mode === "offer") return;
    const t = setTimeout(() => setError(null), 7000);
    return () => clearTimeout(t);
  }, [error, mode]);

  // Stop listening if the box goes away mid-recording.
  const recording = useRef(false);
  recording.current = mode === "recording";
  useEffect(() => () => {
    if (recording.current) api.voiceCancel().finally(() => (anyRecording = false));
  }, []);

  // ⌃M toggles the mic of the message box you're typing in. While recording,
  // ⌃M anywhere stops it (only one recording runs at a time).
  const wrap = useRef<HTMLSpanElement>(null);
  const clickRef = useRef<() => void>(() => {});
  clickRef.current = click;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.metaKey || e.altKey || e.key.toLowerCase() !== "m") return;
      const box = wrap.current?.closest("footer, label, .team-post-row, .card");
      const focused = document.activeElement;
      const mine = !!box && !!focused && box.contains(focused) && /^(TEXTAREA|INPUT)$/.test(focused.tagName);
      if (handledKey === e || (recording.current ? false : !mine || anyRecording)) return;
      handledKey = e;
      e.preventDefault();
      clickRef.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    const finish = () => {
      if (recording.current && wrap.current?.closest(".team-view")) clickRef.current();
    };
    window.addEventListener("finish-team-mic", finish);
    return () => window.removeEventListener("finish-team-mic", finish);
  }, []);

  async function click() {
    setError(null);
    if (mode === "recording") {
      setMode("working");
      try {
        let text = "";
        try {
          text = await api.voiceStop();
        } finally {
          anyRecording = false;
        }
        if (!mounted.current) return;
        if (text) onText(text);
        else setError("Didn't catch anything. Try again a little closer to the mic.");
      } catch (e) {
        setError(String(e));
      }
      if (mounted.current) setMode("idle");
      return;
    }
    if (mode === "working" || mode === "downloading") return;
    if (mode === "offer") {
      setMode("idle");
      return;
    }
    const s = await api.voiceStatus().catch((e) => setError(String(e)));
    if (!s) return;
    setStatus(s);
    if (!s.ready) {
      setMode(s.downloading ? "downloading" : "offer");
      return;
    }
    try {
      if (anyRecording) return;
      anyRecording = true;
      await api.voiceStart();
      if (!mounted.current) {
        // The box went away while the mic was starting.
        api.voiceCancel().finally(() => (anyRecording = false));
        return;
      }
      setMode("recording");
    } catch (e) {
      anyRecording = false;
      setError(String(e));
    }
  }

  async function download() {
    setError(null);
    try {
      await api.voiceDownload();
      setMode("downloading");
    } catch (e) {
      setError(String(e));
    }
  }

  const pct = status?.downloading ? Math.floor((100 * status.downloading[0]) / Math.max(1, status.downloading[1])) : 0;
  const title =
    mode === "recording"
      ? "Listening… click or ⌃M to stop (Esc cancels)"
      : mode === "working"
        ? "Writing down what you said…"
        : mode === "downloading"
          ? `Getting voice typing ready… ${pct}%`
          : "Talk instead of typing (⌃M)";

  return (
    <span className={"mic-wrap " + className} ref={wrap}>
      <button
        type="button"
        className={"mic " + mode}
        onClick={click}
        title={title}
        aria-label={title}
        aria-pressed={mode === "recording"}
        style={{ ["--lvl" as string]: Math.min(1, level * 3).toFixed(2) }}
      >
        {mode === "working" ? (
          <span className="mic-spin" />
        ) : mode === "downloading" ? (
          <span className="mic-pct">{pct}%</span>
        ) : mode === "recording" ? (
          <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden>
            <rect x="6" y="6" width="12" height="12" rx="2.5" fill="currentColor" />
          </svg>
        ) : (
          <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round">
            <rect x="9" y="3" width="6" height="11" rx="3" />
            <path d="M5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21" />
          </svg>
        )}
      </button>
      {mode === "offer" && (
        <div className="mic-pop" role="dialog">
          <div>Talk instead of typing.</div>
          <div className="muted small">
            Uses Whisper, OpenAI's open-source speech model, running right on this Mac: private, free, and it doesn't use your AI
            limits. One-time {status?.modelMb ?? 870} MB download. Works in 99 languages and detects which one you're speaking.
          </div>
          {error && <div className="mic-err small">{error}</div>}
          <div className="row end">
            <button className="ghost small" onClick={() => setMode("idle")}>
              Not now
            </button>
            <button className="small" onClick={download}>
              Download
            </button>
          </div>
        </div>
      )}
      {error && mode !== "offer" && (
        <div className="mic-pop error" role="alert" onClick={() => setError(null)}>
          {error}
        </div>
      )}
    </span>
  );
}
