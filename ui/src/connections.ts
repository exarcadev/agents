import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "./api";
import { loadCatalog, refreshCatalog } from "./modelCatalog";
import type { ConnectorUpdate, ConnectProgress, Detected, OtherAi } from "./types";

export type Kind = Detected["kind"];

const ON_THIS_MAC = /^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])(:|\/|$)/i;

export const ready = (d: Detected) => !d.disconnected && d.installed && d.signedIn !== false && !d.missing;

/** The official AIs on this computer, and connecting them. Everything updates
 *  by itself: while something is being set up, after a step in Terminal, and
 *  when you come back to the window. */
export function useConnections(onError: (e: string) => void) {
  const [found, setFound] = useState<Detected[] | null>(null);
  const [progress, setProgress] = useState<Partial<Record<Kind, ConnectProgress>>>({});
  const [checking, setChecking] = useState(false);
  /** The AIs the owner added, for the sidebar and Settings alike. */
  const [others, setOthers] = useState<OtherAi[]>([]);
  useEffect(() => {
    api.otherAis().then(setOthers).catch((e) => onError(String(e)));
  }, [onError]);
  /** Of the added AIs that run on this Mac, such as Ollama: which answer. */
  const [awake, setAwake] = useState<Record<string, boolean>>({});
  const lookAwake = useCallback(() => {
    for (const o of others) {
      if (o.provider.kind !== "openAiCompatible" || !ON_THIS_MAC.test(o.provider.baseUrl)) continue;
      const set = (on: boolean) => setAwake((now) => (now[o.id] === on ? now : { ...now, [o.id]: on }));
      api.endpointModels(o.provider.baseUrl, null, o.id).then(
        () => set(true),
        // An answer it didn't like, such as a wrong key, is still an answer.
        (e) => set(!/nothing is answering/i.test(String(e))),
      );
    }
  }, [others]);
  useEffect(() => {
    lookAwake();
    const visible = () => document.visibilityState !== "hidden" && lookAwake();
    const t = setInterval(visible, 30_000);
    window.addEventListener("focus", visible);
    return () => {
      clearInterval(t);
      window.removeEventListener("focus", visible);
    };
  }, [lookAwake]);
  /** Terminal was opened for a step: look every few seconds until it worked. */
  const [watch, setWatch] = useState<{ kind: Kind; until: number } | null>(null);
  const looking = useRef<Promise<void> | null>(null);
  const wasReady = useRef<Set<Kind> | null>(null);

  const look = useCallback(() => {
    looking.current ??= api
      .detectProviders()
      .then((list) => {
        setFound(list);
        const now = new Set(list.filter(ready).map((d) => d.kind));
        // A newly connected AI: read its model list, so it can be picked.
        const before = wasReady.current;
        wasReady.current = now;
        if (before && [...now].some((k) => !before.has(k))) refreshCatalog().catch(() => {});
      })
      .catch((e) => onError(String(e)))
      .finally(() => {
        looking.current = null;
      });
    return looking.current;
  }, [onError]);

  useEffect(() => {
    look();
  }, [look]);

  // A look that began earlier may have missed what just changed.
  const lookAfresh = useCallback(async () => {
    await looking.current;
    await look();
  }, [look]);

  const shown = useRef(progress);
  /** Read how the setups are going. When one has ended, look before showing
   *  that, so its row goes straight to Connected. */
  const follow = useCallback(async () => {
    const next = await api.connectStatus().catch(() => null);
    if (!next) return;
    const kinds = Object.keys(shown.current) as Kind[];
    const ended = kinds.some((k) => shown.current[k]?.running && !next[k]?.running);
    shown.current = next;
    if (ended) await lookAfresh();
    setProgress(shown.current);
  }, [lookAfresh]);
  useEffect(() => {
    follow();
  }, [follow]);

  const allReady = !!found?.every(ready);
  useEffect(() => {
    if (allReady) return;
    let last = 0;
    const back = () => {
      if (Date.now() - last < 5000) return;
      last = Date.now();
      look();
    };
    window.addEventListener("focus", back);
    return () => window.removeEventListener("focus", back);
  }, [allReady, look]);

  useEffect(() => {
    if (!watch) return;
    if (found?.some((d) => d.kind === watch.kind && ready(d))) return setWatch(null);
    const t = setInterval(() => (Date.now() > watch.until ? setWatch(null) : look()), 5000);
    return () => clearInterval(t);
  }, [found, watch, look]);

  // Newer connectors: looked for at the start, once a day and with ↻.
  const [updates, setUpdates] = useState<ConnectorUpdate[]>([]);
  const [updating, setUpdating] = useState<Kind | null>(null);
  const looked = useRef(0);
  const lookForUpdates = useCallback(async () => {
    try {
      setUpdates(await api.connectorUpdates());
      looked.current = Date.now();
    } catch {
      // Offline: the next hour tries again.
    }
  }, []);
  useEffect(() => {
    lookForUpdates();
    const t = setInterval(() => Date.now() - looked.current > 24 * 60 * 60_000 && lookForUpdates(), 60 * 60_000);
    return () => clearInterval(t);
  }, [lookForUpdates]);
  const update = async (kind: Kind) => {
    setUpdating(kind);
    try {
      await api.updateConnector(kind);
      await loadCatalog();
    } catch (e) {
      onError(String(e));
    }
    await lookForUpdates();
    setUpdating(null);
  };

  const running = Object.values(progress).some((p) => p?.running);
  useEffect(() => {
    if (!running) return;
    const t = setInterval(follow, 700);
    return () => clearInterval(t);
  }, [running, follow]);

  const connect = async (kind: Kind) => {
    try {
      await api.connectStart(kind);
      await follow();
    } catch (e) {
      onError(String(e));
    }
  };
  const cancel = async (kind: Kind) => {
    await api.connectCancel(kind).catch((e) => onError(String(e)));
    await follow();
  };
  const useTerminal = async (kind: Kind, step: "install" | "login") => {
    // Two sign-ins at once would get in each other's way, and an old error
    // shouldn't outlive the step done by hand.
    await cancel(kind);
    setWatch({ kind, until: Date.now() + 15 * 60_000 });
    api.openInTerminal(kind, step).catch((e) => onError(String(e)));
  };
  /** The AI you are asked about disconnecting. */
  const [disconnecting, setDisconnecting] = useState<Detected | null>(null);
  const recheck = () => {
    setChecking(true);
    // Also re-read each CLI's model list, so new versions appear.
    refreshCatalog().catch(() => {});
    lookForUpdates();
    lookAwake();
    lookAfresh().finally(() => setChecking(false));
  };
  return { found, progress, checking, recheck, lookAfresh, disconnecting, setDisconnecting, connect, cancel, useTerminal, updates, updating, update, others, setOthers, awake };
}

export type Connections = ReturnType<typeof useConnections>;
