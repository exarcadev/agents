import { composing } from "./keys";
import { zoomBy, zoomNow } from "./zoom";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { confirm, open } from "@tauri-apps/plugin-dialog";
import { api, onHubEvent } from "./api";
import type { Agent, AgentStatus, ChatMessage, ModelPick, PlanLimits, Project, ProjectSettings, ResearchStatus, Role, Usage } from "./types";
import { Results } from "./components/Results";
import { DeleteProject } from "./components/DeleteProject";
import { ArchivedBanner } from "./components/ArchivedBanner";
import { loadCatalog } from "./modelCatalog";
import { AgentSettings } from "./components/AgentSettings";
import { ConnectAgents } from "./components/ConnectAgents";
import { SideHeading, useOpen } from "./components/SideSection";
import { ABOUT, ConnectAis } from "./components/ConnectAis";
import { Disconnect } from "./components/Disconnect";
import { ready, useConnections } from "./connections";
import { Guide } from "./components/Guide";
import { Shortcuts } from "./components/Shortcuts";
import { Trouble, useAskHelp } from "./components/Trouble";
import { Icon } from "./components/Icon";
import { finishTeamMic } from "./components/MicButton";
import { Notes } from "./components/Notes";
import { TopBar } from "./components/TopBar";
import { AppSettings, ProjectSettings as ProjectSettingsModal } from "./components/ProjectSettings";
import { Team } from "./components/Team";
import { UsagePanel, UsagePill } from "./components/Usage";

type Editing = { agent: Agent } | null;

/** How many archived projects the sidebar lists before "Show all". */
const ARCHIVED_SHOWN = 5;
const NEW_PROJECT = "New project: name it, then pick where its folder goes. With no name, the folder you pick becomes the project. Picking a folder that already holds a project from this app brings that project back.";

export default function App() {
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectId, setProjectId] = useState<string | null>(null);
  const [naming, setNaming] = useState(false);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [renameText, setRenameText] = useState("");
  const [newName, setNewName] = useState("");
  const [agents, setAgents] = useState<Agent[]>([]);
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [showSettings, setShowSettings] = useState(false);
  const [, setCatalogReady] = useState(0);
  useEffect(() => {
    loadCatalog()
      .then(() => setCatalogReady((n) => n + 1))
      .catch(() => {});
  }, []);
  const [view, setView] = useState<"team" | "notes">("team");
  // The picked note (undefined: none picked yet, so the page picks one), and
  // the search over all of them.
  const [note, setNote] = useState<string | null | undefined>(undefined);
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<number | null>(null);
  const search = useRef<HTMLInputElement>(null);
  const inNotes = view === "notes" && !!projectId;
  useEffect(() => {
    setNote(undefined);
    setQuery("");
  }, [projectId]);
  useEffect(() => {
    if (!inNotes) return;
    finishTeamMic();
    const key = (e: KeyboardEvent) => {
      if (e.key !== "/" || e.metaKey || e.ctrlKey || document.querySelector(".modal-backdrop")) return;
      if ((e.target as HTMLElement).closest?.("input, textarea, select")) return;
      e.preventDefault();
      search.current?.focus();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [inNotes]);
  const [research, setResearch] = useState<ResearchStatus | null>(null);
  const [walls, setWalls] = useState<Record<string, boolean>>({});
  const [usage, setUsage] = useState<Record<string, Usage>>({});
  const [plans, setPlans] = useState<PlanLimits[]>([]);
  // Every plan you have, in use or not: read once at start, so the Usage
  // panel has them all as it opens, then again while it's open.
  const [allPlans, setAllPlans] = useState<PlanLimits[] | null>(null);
  const [showUsage, setShowUsage] = useState(false);
  const [guide, setGuide] = useState(false);
  const [trouble, setTrouble] = useState<"ask" | "fixes" | null>(null);
  const help = useAskHelp();
  const [shortcuts, setShortcuts] = useState(false);
  const [planTick, setPlanTick] = useState(0);
  const [status, setStatus] = useState<Record<string, AgentStatus>>({});
  const [roles, setRoles] = useState<Role[]>([]);
  const [editing, setEditing] = useState<Editing>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [sidebarHidden, setSidebarHidden] = useState(() => localStorage.getItem("sidebarHidden") === "1");
  const toggleSidebar = () =>
    setSidebarHidden((h) => {
      localStorage.setItem("sidebarHidden", h ? "0" : "1");
      return !h;
    });
  useEffect(() => {
    // View > Show/Hide Sidebar (⌘S) comes from the app menu.
    // While the shortcuts list is open, the other shortcuts do nothing.
    const listOpen = () => !!document.querySelector(".ex-shortcuts-back");
    const un = listen("toggle-sidebar", () => !listOpen() && toggleSidebar());
    // Settings… (⌘,) and the Help menu. A dialog that's open stays in front.
    // Keys shouldn't reach the box you were typing in, behind the new one.
    const free = () => {
      if (listOpen() || document.querySelector(".modal-backdrop")) return false;
      (document.activeElement as HTMLElement | null)?.blur();
      setMenu(null);
      return true;
    };
    const unSettings = listen("show-settings", () => free() && setShowSettings(true));
    const unView = listen<"team" | "notes">("show-view", (e) => {
      if (!listOpen() && !document.querySelector(".modal-backdrop")) setView(e.payload);
    });
    const unGuide = listen("show-guide", () => free() && setGuide(true));
    // Someone who can't connect an AI needs it most: it takes that window's place
    // (connecting carries on). Other dialogs may hold changes, so they stay.
    const unTrouble = listen("show-trouble", () => {
      if (listOpen() || (!document.querySelector(".modal.connect-ais") && !free())) return;
      setConnecting(false);
      setWelcome(false);
      setTrouble("fixes");
    });
    // View > Zoom In, Zoom Out, Actual Size: over anything that's open too.
    const unZoom = listen<number>("zoom", (e) => zoomBy(e.payload));
    // A menu item has one key, and Zoom In's is ⌘=. With Shift (macOS then
    // still says "=") and on the number pad, the page takes it.
    const plus = (e: KeyboardEvent) => {
      if ((e.metaKey && e.key === "+") || (e.metaKey && e.shiftKey && e.key === "=")) {
        e.preventDefault();
        zoomBy(1);
      }
    };
    window.addEventListener("keydown", plus, true);
    // Opens over a dialog too, which stays as it was.
    const unShortcuts = listen("toggle-shortcuts", () => {
      setMenu(null);
      setShortcuts((open) => !open);
    });
    return () => {
      un.then((f) => f());
      unSettings.then((f) => f());
      unView.then((f) => f());
      unGuide.then((f) => f());
      unTrouble.then((f) => f());
      unShortcuts.then((f) => f());
      unZoom.then((f) => f());
      window.removeEventListener("keydown", plus, true);
    };
  }, []);
  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => setNotice(null), 4000);
    return () => clearTimeout(t);
  }, [notice]);
  const [offline, setOffline] = useState(!navigator.onLine);
  useEffect(() => {
    const check = () => setOffline(!navigator.onLine);
    window.addEventListener("online", check);
    window.addEventListener("offline", check);
    return () => {
      window.removeEventListener("online", check);
      window.removeEventListener("offline", check);
    };
  }, []);
  const unsavedWhat = useRef<(() => Promise<boolean>) | null>(null);
  const fail = useCallback((e: unknown) => setError(String(e)), []);

  // The first start on a computer with no AI connected yet opens the
  // welcome; after that it's a button under Connections.
  const connections = useConnections(fail);
  const [connecting, setConnecting] = useState(false);
  const [welcome, setWelcome] = useState(false);
  useEffect(() => {
    if (!connections.found || localStorage.getItem("welcomed")) return;
    localStorage.setItem("welcomed", "1");
    if (connections.found.some(ready)) return;
    setWelcome(true);
    setConnecting(true);
  }, [connections.found]);

  const project = projects.find((p) => p.id === projectId) ?? null;
  // The settings on screen belong to one project: never save them to the next.
  useEffect(() => setShowSettings(false), [project?.id]);
  // Nor does an error from one project belong over another.
  useEffect(() => setError(null), [projectId]);
  // A long Archived list starts with its first few.
  const [allArchived, setAllArchived] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [projectsOpen, openProjects] = useOpen("sideProjects");
  const [archivedOpen, openArchived] = useOpen("sideArchived");
  const loadProjects = useCallback(async () => {
    const ps = await api.listProjects();
    setProjects(ps);
    setLoaded(true);
    // Open on a live project: an archived one only when it is all there is.
    setProjectId((cur) => cur ?? (ps.find((p) => !p.settings.archived) ?? ps[0])?.id ?? null);
  }, []);

  // Archiving the open project moves you to a live one; it waits under Archived.
  const archive = useCallback(
    async (id: string) => {
      await api.setArchived(id, true);
      const ps = await api.listProjects();
      setProjects(ps);
      const next = projectId === id ? ps.find((p) => !p.settings.archived)?.id ?? id : projectId;
      setProjectId(next);
      // The one you just archived is in sight, however long the list.
      if (ps.filter((p) => p.settings.archived).findIndex((p) => p.id === id) >= ARCHIVED_SHOWN) setAllArchived(true);
      const name = ps.find((p) => p.id === id)?.name;
      if (name) setNotice(`Archived ${name}. It's under Archived in the sidebar.`);
    },
    [projectId],
  );
  const unarchive = useCallback(
    async (id: string) => {
      await api.setArchived(id, false);
      await loadProjects();
      const name = projects.find((p) => p.id === id)?.name;
      if (name) setNotice(`${name} is back under Projects.`);
    },
    [projects, loadProjects],
  );

  useEffect(() => {
    loadProjects().catch(fail);
    api.rolePresets().then(setRoles).catch(fail);
  }, [loadProjects, fail]);

  useEffect(() => {
    // Nothing of the last project stays on screen, and an answer that comes
    // after you've moved on is dropped.
    setAgents([]);
    setMessages([]);
    if (!projectId) return;
    let current = true;
    Promise.all([api.listAgents(projectId), api.listMessages(projectId)])
      .then(([a, m]) => {
        if (!current) return;
        setAgents(a);
        // Messages that came in live while the list was loading stay.
        setMessages((live) => [...m, ...live.filter((x) => !m.some((y) => y.id === x.id))]);
      })
      .catch((e) => current && fail(e));
    return () => {
      current = false;
    };
  }, [projectId, fail]);

  useEffect(() => {
    if (!projectId) return;
    let current = true;
    api
      .listUsage(projectId)
      .then((us) => current && setUsage(Object.fromEntries(us.filter((u) => u.agentId).map((u) => [u.agentId!, u]))))
      .catch(() => current && setUsage({}));
    return () => {
      current = false;
    };
  }, [projectId]);

  // The Usage panel's refresh button: plan limits read afresh, plus this project's counts.
  const refreshUsage = async () => {
    const [ps, us] = await Promise.all([api.planLimits(true, true), projectId ? api.listUsage(projectId) : Promise.resolve(null)]);
    setAllPlans(ps);
    if (us) setUsage(Object.fromEntries(us.filter((u) => u.agentId).map((u) => [u.agentId!, u])));
  };

  // Plan limits: on start, after agent turns (at most every 10 s), and every minute.
  useEffect(() => {
    const t = setTimeout(() => api.planLimits().then(setPlans).catch(() => {}), planTick ? 10000 : 0);
    return () => clearTimeout(t);
  }, [planTick]);
  const readAllPlans = () => api.planLimits(true).then(setAllPlans).catch(() => {});
  const readAllAtStart = useRef(true);
  useEffect(() => {
    // At start, and right away each time the panel opens.
    if (showUsage || readAllAtStart.current) readAllPlans();
    readAllAtStart.current = false;
  }, [showUsage]);
  useEffect(() => {
    // While it's open: with the other plan checks (after turns and each minute).
    if (!showUsage || !planTick) return;
    const t = setTimeout(readAllPlans, 10000);
    return () => clearTimeout(t);
  }, [planTick]);
  useEffect(() => {
    const i = setInterval(() => setPlanTick((n) => n + 1), 60000);
    return () => clearInterval(i);
  }, []);
  // Plan cards follow the AIs in use (and installed), so re-check when agents of a new kind appear or go.
  const agentKinds = [...new Set(agents.map((a) => a.config.provider.kind))].sort().join(",");
  const seenKinds = useRef<string | null>(null);
  useEffect(() => {
    if (seenKinds.current !== null && seenKinds.current !== agentKinds) api.planLimits().then(setPlans).catch(() => {});
    seenKinds.current = agentKinds;
  }, [agentKinds]);

  // Notes change as agents work: re-read them at most every 2 seconds.
  const [vaultTick, setVaultTick] = useState(0);
  const [notesTick, setNotesTick] = useState(0);
  const lastRead = useRef(0);
  useEffect(() => {
    if (!projectId) return;
    const t = setTimeout(() => {
      lastRead.current = Date.now();
      setNotesTick((n) => n + 1);
      api.researchStatus().then(setResearch).catch(() => setResearch(null));
    }, vaultTick ? Math.max(0, lastRead.current + 2000 - Date.now()) : 0);
    return () => clearTimeout(t);
  }, [projectId, vaultTick]);

  // Live updates from the hub.
  useEffect(() => {
    let current = true;
    const heard: Record<string, AgentStatus> = {};
    const un = onHubEvent((e) => {
      if (e.type === "message") {
        const m = e.message;
        if (m.projectId !== projectId) return;
        if (m.kind.type !== "thought" && m.kind.type !== "agent") setVaultTick((n) => n + 1);
        setMessages((cur) => {
          const i = cur.findIndex((x) => x.id === m.id);
          if (i === -1) return [...cur, m];
          const next = cur.slice();
          next[i] = m;
          return next;
        });
      } else if (e.type === "agentStatus") {
        heard[e.agentId] = e.status;
        setStatus((s) => ({ ...s, [e.agentId]: e.status }));
      } else if (e.type === "usage") {
        const u = e.usage;
        if (u.projectId !== projectId || !u.agentId) return;
        setUsage((cur) => ({ ...cur, [u.agentId!]: u }));
        setPlanTick((n) => n + 1);
      } else if (e.type === "changed") {
        loadProjects().catch(fail);
        setVaultTick((n) => n + 1);
        if (projectId) api.listAgents(projectId).then((a) => current && setAgents(a)).catch(() => {});
      }
    });
    // What changed while nobody listened: before the page (re)loaded, or
    // between two projects.
    un.then(() => api.agentStatuses())
      .then((now) => current && setStatus((s) => ({ ...s, ...now, ...heard })))
      .catch(() => {});
    return () => {
      current = false;
      un.then((f) => f());
    };
  }, [projectId, loadProjects, fail]);

  // window.prompt() is a no-op in the macOS webview, so the name comes from an inline field.
  /** False when no folder was picked. */
  async function newProject(rawName: string): Promise<boolean> {
    const name = rawName.trim();
    const [home] = await api.projectsHome().catch(() => ["", null] as [string, string | null]);
    const folder = await open({ directory: true, defaultPath: home || undefined, title: name ? "Where to put the project (it gets its own folder inside)" : "The project's own folder (no new one is made)" });
    if (typeof folder !== "string") return false;
    // A folder that already holds a project brings it back; with no name,
    // the folder you picked becomes the project as it is.
    // Already in the sidebar: just go there.
    const norm = (f: string) => f.replace(/\/+$/, "");
    const open1 = projects.find((p) => [norm(folder), name ? `${norm(folder)}/${name}` : ""].includes(norm(p.folder)));
    if (open1) {
      setProjectId(open1.id);
      setNotice(`Already open: ${open1.name}`);
      return true;
    }
    const inside = name ? `${folder.replace(/\/$/, "")}/${name.replace(/[/:\\]/g, "-")}` : "";
    const existing = (await api.isProjectFolder(folder)) ? folder : inside && (await api.isProjectFolder(inside)) ? inside : !name ? folder : null;
    if (existing) {
      const p = await api.openExisting(existing, name);
      await loadProjects();
      setProjectId(p.id);
      return true;
    }
    // Next time the picker opens where you chose this time.
    api.setProjectsHome(folder).catch(() => {});
    const p = await api.createProject(name, folder);
    await loadProjects();
    setProjectId(p.id);
    return true;
  }

  const [folderOk, setFolderOk] = useState(true);
  useEffect(() => {
    if (!projectId) return;
    const check = () => api.folderAvailable(projectId).then(setFolderOk).catch(() => setFolderOk(true));
    check();
    const t = setInterval(check, 15000);
    return () => clearInterval(t);
  }, [projectId]);
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(null);
  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    // Pressing the top bar moves the window, so no click may follow.
    const press = (e: MouseEvent) => {
      if (!(e.target as Element).closest(".ctx-menu")) close();
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      close();
    };
    window.addEventListener("keydown", esc, true);
    window.addEventListener("click", close);
    window.addEventListener("mousedown", press, true);
    return () => {
      window.removeEventListener("keydown", esc, true);
      window.removeEventListener("click", close);
      window.removeEventListener("mousedown", press, true);
    };
  }, [menu]);
  const [deleting, setDeleting] = useState<string | null>(null);
  const deletingProject = projects.find((x) => x.id === deleting);
  const projectMenuAt = (e: React.MouseEvent, id: string) => {
    e.preventDefault();
    setMenu({ id, x: e.clientX, y: e.clientY });
  };
  const projectMenu = menu && (
    <div className="ctx-menu" style={{ left: menu.x / zoomNow(), top: menu.y / zoomNow() }}>
      <button onClick={() => api.showProjectFolder(menu.id).catch((e) => setError(String(e)))}>Show in Finder</button>
      <button onClick={() => { const p = projects.find((x) => x.id === menu.id); if (p) startRename(p); }}>Rename</button>
      <button
        onClick={async () => {
          const f = await open({ directory: true, title: "Move the project into…" });
          if (typeof f !== "string") return;
          api
            .moveProject(menu.id, f)
            .then(loadProjects)
            .catch((e) => setError(String(e)));
        }}
      >
        Move project…
      </button>
      {projects.find((x) => x.id === menu.id)?.settings.archived ? (
        <button onClick={() => unarchive(menu.id).catch((e) => setError(String(e)))}>Unarchive</button>
      ) : (
        <button onClick={() => archive(menu.id).catch((e) => setError(String(e)))}>Archive</button>
      )}
      <button className="danger-text" onClick={() => setDeleting(menu.id)}>
        Delete project…
      </button>
    </div>
  );

  function startRename(p: Project) {
    setRenaming(p.id);
    setRenameText(p.name);
    setSidebarHidden(false); // the name is edited in its row there
  }

  async function finishRename() {
    const id = renaming;
    const name = renameText.trim();
    setRenaming(null);
    const p = projects.find((x) => x.id === id);
    if (!p || !name || name === p.name) return;
    await api.updateProject(p.id, name, p.settings);
    await loadProjects();
  }

  async function saveSettings(settings: ProjectSettings) {
    if (!project) return;
    await api.updateProject(project.id, project.name, settings);
    await loadProjects();
  }

  // An archived project asks nothing; its cards are back once you unarchive it.
  const asleep = !!project?.settings.archived;
  const pending = useMemo(() => (asleep ? [] : messages.filter((m) => m.kind.type === "permission" && !m.kind.resolved)), [messages, asleep]);
  const planWaits = pending.some((m) => m.kind.type === "permission" && m.kind.category === "assign");
  const needsTotal = pending.length;
  const anyWorking = agents.some((a) => status[a.id] === "working" || status[a.id] === "starting");
  // macOS's word on each running agent's wall: whenever one starts, ends or
  // stops (a short turn is over before the next look), and while they work.
  const doing = agents.map((a) => `${a.id} ${status[a.id] ?? ""}`).join();
  useEffect(() => {
    let current = true;
    const check = () => api.agentWalls().then((w) => current && setWalls(w)).catch(() => {});
    check();
    return () => void (current = false);
  }, [doing]);
  useEffect(() => {
    if (!anyWorking) return;
    const check = () => api.agentWalls().then(setWalls).catch(() => {});
    const t = setInterval(check, 10000);
    return () => clearInterval(t);
  }, [anyWorking]);

  function jumpToNeeds() {
    // On the Notes page, what waits for you is a card you can answer there.
    const next = pending[0]?.kind;
    if (inNotes && next?.type === "permission") {
      setQuery("");
      setNote("need:" + next.requestId);
      return;
    }
    document.querySelector(".need-card")?.scrollIntoView({ behavior: "smooth", block: "center", inline: "center" });
  }

  const archived = projects.filter((p) => p.settings.archived);
  const projectRow = (p: Project) =>
    renaming === p.id ? (
            <input
              key={p.id}
              className="project rename"
              aria-label="Project name"
              autoFocus
              value={renameText}
              onChange={(e) => setRenameText(e.target.value)}
              onFocus={(e) => e.target.select()}
              onBlur={() => finishRename().catch(fail)}
              onKeyDown={(e) => {
                if (composing(e)) return;
                if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                if (e.key === "Escape") setRenaming(null);
              }}
            />
          ) : (
          <button
            key={p.id}
            className={"project" + (p.id === projectId ? " active" : "")}
            onClick={() => setProjectId(p.id)}
            onDoubleClick={() => startRename(p)}
            onContextMenu={(e) => projectMenuAt(e, p.id)}
            title={`${p.folder}\nDouble-click to rename · right-click for more`}
          >
            {p.name}
          </button>
          );
  // The open project always has a row, also past the first few.
  const archivedShown = allArchived ? archived : archived.filter((p, i) => i < ARCHIVED_SHOWN || p.id === projectId || p.id === renaming);

  return (
    <div className={sidebarHidden ? "app no-sidebar" : "app"}>
      {projectMenu}
      {deletingProject && (
        <DeleteProject
          project={deletingProject}
          onClose={() => setDeleting(null)}
          onDone={async () => {
            setDeleting(null);
            if (projectId === deletingProject.id) setProjectId(null);
            await loadProjects();
          }}
        />
      )}
      <TopBar working={anyWorking}>
        {project ? (
          <h1
            data-tauri-drag-region="false"
            onDoubleClick={() => startRename(project)}
            onContextMenu={(e) => projectMenuAt(e, project.id)}
            title={`${project.name}\n${project.folder}\nDouble-click to rename · right-click for more`}
          >
            {project.name}
          </h1>
        ) : (
          <h1>Agents</h1>
        )}
        <button className="icon" aria-label={sidebarHidden ? "Show sidebar" : "Hide sidebar"} title={`${sidebarHidden ? "Show" : "Hide"} sidebar (⌘S)`} onClick={toggleSidebar}>
          <Icon name="sidebar" />
        </button>
        {project && (
          <div className="view-seg" role="group" aria-label="Page">
            <button aria-pressed={!inNotes} title="The agents and their chats (⌘1)" onClick={() => setView("team")}>
              Team
            </button>
            <button aria-pressed={inNotes} title="What was asked, found, decided and made (⌘2)" onClick={() => setView("notes")}>
              Notes
            </button>
          </div>
        )}
        <span className="grow">
          {inNotes && (
            <label className="note-search">
              <Icon name="search" />
              <input
                ref={search}
                type="search"
                placeholder="Search every note"
                aria-label="Search every note"
                autoComplete="off"
                spellCheck={false}
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key !== "Escape") return;
                  if (query) setQuery("");
                  else e.currentTarget.blur();
                }}
              />
              {query.trim() && found !== null && <output>{found} found</output>}
            </label>
          )}
        </span>
        {project && (
          <button className={"needs" + (needsTotal ? " on" : "")} onClick={jumpToNeeds} disabled={!needsTotal}>
            {needsTotal} need{needsTotal === 1 ? "s" : ""} you
          </button>
        )}
        <UsagePill plans={plans} onOpen={() => setShowUsage(true)} />
        {project &&
          (project.settings.archived || !folderOk ? null : anyWorking ? (
            <button className="ghost" onClick={() => api.stopRun(project.id).catch(fail)}>
              Stop run
            </button>
          ) : (
            <>
            {/* Nobody is working, but the run isn't over (say, the lead waits for your answer). */}
            {project.settings.runActive && (
              <button className="ghost" onClick={() => api.stopRun(project.id).catch(fail)}>
                Stop run
              </button>
            )}
            {!(project.settings.runActive && planWaits) && <button
              title={project.settings.goal.trim() ? "The lead splits the work and starts each part" : "Tell the lead what you want in the What first"}
              onClick={async () => {
                if (unsavedWhat.current && !(await unsavedWhat.current())) return;
                api.startRun(project.id).catch(fail);
              }}
            >
              {project.settings.runActive ? "Carry on" : "Start run"}
            </button>}
            </>
          ))}
        <button className="icon" title="Settings (⌘,)" aria-label="Settings" onClick={() => setShowSettings(true)}>
          <Icon name="gear" />
        </button>
      </TopBar>
      <div className="drag-strip" data-tauri-drag-region />
      {!sidebarHidden && <aside className="sidebar">
        <SideHeading title="Projects" count={projects.length - archived.length} open={projectsOpen} onOpen={openProjects} onAdd={projects.length > archived.length ? () => setNaming(true) : undefined} addLabel="New project" addTitle={NEW_PROJECT} />
        {naming ? (
          <form
            className="new-project"
            // macOS gives a pressed button no focus, so the empty field would
            // lose it to nothing and close this before the click counts.
            onMouseDown={(e) => {
              if ((e.target as Element).closest("button")) e.preventDefault();
            }}
            onBlur={(e) => {
              if (!e.currentTarget.contains(e.relatedTarget as Node | null) && !newName.trim()) setNaming(false);
            }}
            onSubmit={(e) => {
              e.preventDefault();
              const name = newName;
              setNaming(false);
              setNewName("");
              newProject(name)
                .then((made) => {
                  if (made) return openProjects(true);
                  // The name is still there when you back out of the folder picker.
                  setNewName(name);
                  setNaming(!!name.trim());
                })
                .catch(fail);
            }}
          >
            <div className="name-field">
            <input
              autoFocus
              placeholder="Project name"
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  setNaming(false);
                  setNewName("");
                }
              }}
            />
            <button
              type="button"
              className="icon clear-name"
              aria-label="Cancel new project"
              onClick={() => {
                setNaming(false);
                setNewName("");
              }}
            >
              ×
            </button>
            </div>
            <button type="submit">
              Choose folder…
            </button>
          </form>
        ) : (
          // Nothing to list yet, so say it in full.
          loaded && projects.length === archived.length && (
            <button className="ghost" onClick={() => setNaming(true)} title={NEW_PROJECT}>
              + New project
            </button>
          )
        )}
        {projectsOpen && <div className="project-list">{projects.filter((p) => !p.settings.archived).map(projectRow)}</div>}
        <div className="archived-list">
          <SideHeading title="Archived" count={archived.length} open={archivedOpen} onOpen={openArchived} />
          {archivedOpen && archivedShown.map((p) => (
            <div className="archived-row" key={p.id}>
              {projectRow(p)}
              {renaming !== p.id && (
                <button
                  className="ghost tiny"
                  aria-label={`Unarchive ${p.name}`}
                  title="Move it back under Projects"
                  // The second click of a double-click can land on the row that slid into its place.
                  onClick={(e) => e.detail < 2 && unarchive(p.id).catch(fail)}
                  onContextMenu={(e) => projectMenuAt(e, p.id)}
                >
                  Unarchive
                </button>
              )}
            </div>
          ))}
          {archivedOpen && (allArchived ? archived.length > ARCHIVED_SHOWN : archivedShown.length < archived.length) && (
            <button className="link muted small" aria-expanded={allArchived} onClick={() => setAllArchived(!allArchived)}>
              {allArchived ? "Show fewer" : `Show all ${archived.length}`}
            </button>
          )}
          {archivedOpen && !archived.length && <div className="muted small archived-none">None yet. Right-click a project to archive it.</div>}
        </div>
        <ConnectAgents connections={connections} onConnect={() => setConnecting(true)} />
        <button className="ghost ask-help" title="Written fixes, and an AI you pick to ask" onClick={() => setTrouble("ask")}>
          Ask Help
        </button>
      </aside>}

      <main className="main">
        {notice && (
          <div className="notice small" role="status" onClick={() => setNotice(null)}>
            {notice}
          </div>
        )}
        {offline && (
          <div className="notice small" role="status">
            This Mac is offline. AIs that need the internet can't answer until it's connected again.
          </div>
        )}
        {error && (
          <div className="error" role="alert" onClick={() => setError(null)}>
            {error} <span className="small">(click to dismiss)</span>
          </div>
        )}
        {!project ? (
          <div className="empty">
            Create a project to start building your team.
            <br />
            <button className="link" onClick={() => setGuide(true)}>
              Read the Quick Guide
            </button>
          </div>
        ) : (
          <>
            {!folderOk && (
              <div className="archived-banner row">
                <span className="grow">
                  <b>Drive not connected.</b> <span className="muted">This project's folder ({project.folder}) isn't available. Connect the drive to work on it.</span>
                </span>
              </div>
            )}
            {project.settings.archived && <ArchivedBanner projectId={project.id} onUnarchive={() => unarchive(project.id).catch(fail)} onError={fail} />}

            {inNotes && (
              <Notes
                key={project.id}
                projectId={project.id}
                agents={agents}
                pending={pending}
                tick={notesTick}
                query={query}
                onFound={setFound}
                selected={note}
                onSelect={setNote}
                onError={fail}
              />
            )}
            {/* Stays in place behind the Notes page, so nothing you typed there is lost. */}
            <div className={"team-view" + (inNotes ? " away" : "")}>
            {project.settings.runFinished && (
              <Results projectId={project.id} refresh={messages.length} reporter={project.settings.reporter ?? { ...project.settings.lead, chatOnly: true }} ruledOut={project.settings.ruledOut} onError={fail} />
            )}
            <Team
              project={project}
              agents={agents}
              status={status}
              usage={usage}
              walls={walls}
              messages={messages}
              pending={pending}
              research={research}
              onLead={(lead: ModelPick) => saveSettings({ ...project.settings, lead }).catch(fail)}
              onEditAgent={(a) => setEditing({ agent: a })}
              onTrouble={() => setTrouble("fixes")}
              onError={fail}
              unsavedWhat={unsavedWhat}
              onNote={(path) => {
                setQuery("");
                setNote(path);
                setView("notes");
              }}
            />
            </div>
          </>
        )}
      </main>
      {guide && (
        <Guide onClose={() => setGuide(false)} />
      )}
      {shortcuts && <Shortcuts onClose={() => setShortcuts(false)} />}

      {showUsage && (
        <UsagePanel
          plans={
            allPlans
              ? [
                  ...allPlans.map((p) => plans.find((q) => q.provider === p.provider) ?? p),
                  ...plans.filter((p) => !allPlans.some((q) => q.provider === p.provider)),
                ]
              : plans
          }
          usage={usage}
          agents={project ? agents : null}
          onClose={() => setShowUsage(false)}
          onRefresh={refreshUsage}
          onError={fail}
        />
      )}
      {editing && project && (
        <AgentSettings
          agent={editing.agent}
          roles={roles}
          onClose={() => setEditing(null)}
          onSave={async (name, config) => {
            try {
              await api.updateAgent(editing.agent.id, name, config);
              setEditing(null);
              setAgents(await api.listAgents(project.id));
            } catch (e) {
              fail(e);
            }
          }}
          onDelete={
            editing.agent.id === project.settings.leadAgentId
              ? undefined
              : async () => {
                  const ok = await confirm(`Remove ${editing.agent.name}? Its page stays in Notes.`, { okLabel: "Remove" }).catch(fail);
                  if (!ok) return;
                  await api.deleteAgent(editing.agent.id).catch(fail);
                  setEditing(null);
                  setAgents(await api.listAgents(project.id));
                }
          }
        />
      )}
      {showSettings &&
        (project ? (
          <ProjectSettingsModal key={project.id} project={project} connections={connections} onConnect={() => setConnecting(true)} covered={connecting || !!trouble || !!connections.disconnecting} onSave={saveSettings} onClose={() => setShowSettings(false)} />
        ) : (
          <AppSettings connections={connections} onConnect={() => setConnecting(true)} covered={connecting || !!trouble || !!connections.disconnecting} onClose={() => setShowSettings(false)} />
        ))}
      {/* After Settings, so they open over it: it may hold changes. */}
      {connecting && (
        <ConnectAis
          connections={connections}
          welcome={welcome}
          onClose={() => {
            setConnecting(false);
            setWelcome(false);
          }}
        />
      )}
      {connections.disconnecting && (
        <Disconnect
          ai={connections.disconnecting}
          name={ABOUT[connections.disconnecting.kind].name}
          onDone={async () => {
            await connections.lookAfresh();
            api.planLimits().then(setPlans).catch(() => {});
            readAllPlans();
          }}
          onClose={() => connections.setDisconnecting(null)}
        />
      )}
      {trouble && (
        <Trouble
          asking={trouble === "ask"}
          projectId={project?.id ?? null}
          onScreen={error}
          help={help}
          connections={connections}
          onConnect={() => {
            setTrouble(null);
            setConnecting(true);
          }}
          onClose={() => setTrouble(null)}
        />
      )}
    </div>
  );
}
