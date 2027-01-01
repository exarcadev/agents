// The whole page in a pretend browser (jsdom), with a stand-in for the Rust
// side. Run with `npm --prefix ui test`. It can't see what the page looks
// like, only what's on it and what it asks the app to do.
import assert from "node:assert/strict";
import fs from "node:fs";
import { after, afterEach, before, beforeEach, test } from "node:test";
import { JSDOM } from "jsdom";
import { createServer } from "vite";

const css = fs.readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
let vite, dom, root, React, createRoot, App, answers, calls, listeners;

const lead = { provider: { kind: "claudeCode" }, model: "opus", effort: "high" };
const project = (id, more = {}) => ({
  id,
  name: id,
  folder: `/p/${id}`,
  createdAt: "2026-01-01T00:00:00Z",
  settings: { goal: "A page", doneCriteria: [], rules: { freeAgentsReadOnly: true, custom: [] }, lead, leadAgentId: `${id}-lead`, turnLimit: 30, approvals: { full: false, allowed: [] }, ...more },
});
const agent = (id, projectId, role) => ({
  id,
  projectId,
  name: id,
  createdAt: "2026-01-01T00:00:00Z",
  config: { ...lead, role: { id: role, name: role, prompt: "" }, trust: "standard", canMessageTeam: true, standingRules: [], part: role === "worker" ? "Copy" : null },
});
const card = (agentId, category, text) => ({
  id: `m-${text}`,
  projectId: "one",
  agentId,
  text,
  createdAt: "2026-01-01T00:00:00Z",
  kind: { type: "permission", requestId: `r-${text}`, category, options: [{ optionId: "yes", name: "Allow", kind: "allow_once" }], resolved: null, flag: null },
});

before(async () => {
  dom = new JSDOM('<!doctype html><div id="root"></div>', { url: "http://localhost/", pretendToBeVisual: true });
  const w = dom.window;
  for (const k of ["window", "document", "localStorage", "HTMLElement", "HTMLTextAreaElement", "Element", "Node", "Event", "KeyboardEvent", "MouseEvent", "MutationObserver"]) globalThis[k] = k === "window" ? w : w[k];
  Object.defineProperty(globalThis, "navigator", { value: w.navigator, configurable: true });
  globalThis.ResizeObserver = w.ResizeObserver = class {
    observe() {}
    disconnect() {}
  };
  w.Element.prototype.scrollIntoView = w.Element.prototype.scrollTo = () => {};
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  let next = 1;
  const callbacks = {};
  w.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main", windowLabel: "main" } },
    transformCallback: (f) => ((callbacks[next] = f), next++),
    unregisterCallback: (id) => delete callbacks[id],
    invoke: async (cmd, args) => {
      if (cmd === "plugin:event|listen") {
        (listeners[args.event] ??= new Set()).add(args.handler);
        return args.handler;
      }
      if (cmd.startsWith("plugin:")) return answers[cmd] ?? null;
      calls.push([cmd, args]);
      const a = answers[cmd];
      return structuredClone(typeof a === "function" ? await a(args) : (a ?? null));
    },
  };
  w.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: (event, id) => listeners[event]?.delete(id) };
  dom.emit = (event, payload) => [...(listeners[event] ?? [])].forEach((id) => callbacks[id]?.({ event, id, payload }));
  vite = await createServer({ server: { middlewareMode: true, hmr: false, ws: false }, appType: "custom", logLevel: "error", optimizeDeps: { noDiscovery: true } });
  listeners = {};
  answers = {};
  calls = [];
  React = (await import("react")).default;
  ({ createRoot } = await import("react-dom/client"));
  App = (await vite.ssrLoadModule("/src/App.tsx")).default;
});
after(async () => {
  await vite.close();
  dom.window.close();
});

beforeEach(() => {
  localStorage.clear();
  calls = [];
  listeners = {};
  answers = {
    list_projects: [project("one"), project("two")],
    list_agents: ({ projectId }) => [agent(`${projectId}-lead`, projectId, "lead"), agent(`${projectId}-worker`, projectId, "worker")],
    list_messages: [],
    list_usage: [],
    plan_limits: [],
    role_presets: [],
    model_catalog: [{}, true],
    refresh_models: {},
    detect_providers: [{ kind: "claudeCode", label: "Claude Code", installed: true, signedIn: true, missing: null }],
    connect_status: {},
    connector_updates: [],
    other_ais: [],
    attachments: [],
    agent_statuses: {},
    agent_walls: {},
    folder_available: true,
    protected_paths: [[], []],
    protection_log: [],
    disk_use: { total: 0, build: 0, buildDirs: [] },
    about_me: ["", ""],
    is_full_screen: false,
    projects_home: ["", null],
  };
});
afterEach(async () => {
  await React.act(async () => root.unmount());
});

const settle = () => React.act(async () => void (await new Promise((r) => setTimeout(r, 30))));
const open = async () => {
  root = createRoot(document.getElementById("root"));
  await React.act(async () => root.render(React.createElement(App)));
  await settle();
};
const $ = (s) => document.querySelector(s);
const limits = (provider, label, windows, more = {}) => ({ provider, label, windows, planType: null, asOf: null, note: null, checkUrl: null, ...more });
const button = (text, within = document) => [...within.querySelectorAll("button")].find((b) => b.textContent.trim() === text);
const click = async (el) => {
  assert.ok(el, "nothing to click");
  await React.act(async () => el.click());
  await settle();
};
const type = (el, text) =>
  React.act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set.call(el, text);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
const press = async (el, key) => {
  await React.act(async () => el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true })));
  await settle();
};
const emit = async (event, payload) => {
  await React.act(async () => dom.emit(event, payload));
  await settle();
};
const sent = (cmd) => calls.filter(([c]) => c === cmd);

test("a folded agent still shows what it needs from you", async () => {
  answers.list_messages = [card("one-worker", "risky", "Delete a.txt")];
  localStorage.setItem("exarca-agents.collapsed.one-worker", "1");
  await open();
  assert.match($("#chat-one-worker.collapsed .need-card").textContent, /Delete a\.txt/);
});

test("an answer is sent once", async () => {
  answers.list_messages = [card("one-lead", "question", "Blue or green?")];
  await open();
  const box = $('[aria-label="Your answer"]');
  await type(box, "Blue");
  await press(box, "Enter");
  await press(box, "Enter");
  assert.equal(sent("answer_question").length, 1);
});

test("a page that loads while agents work offers Stop run", async () => {
  answers.agent_statuses = { "one-lead": "working" };
  await open();
  assert.ok(button("Stop run"));
  assert.ok(!button("Start run"));
});

test("a run where nobody works can be stopped or carried on", async () => {
  answers.list_projects = [project("one", { runActive: true })];
  await open();
  assert.ok(button("Carry on"));
  await click(button("Stop run"));
  assert.equal(sent("stop_run").length, 1);
});

test("a half-typed message is there when you come back", async () => {
  await open();
  await type($("#chat-one-lead footer textarea"), "half typed");
  await click(button("two", $(".sidebar")));
  assert.equal($("#chat-two-lead footer textarea").value, "");
  await click(button("one", $(".sidebar")));
  assert.equal($("#chat-one-lead footer textarea").value, "half typed");
});

// Seen when switching projects on a busy Mac: the next lead can take the place
// of the last one without an empty column in between.
test("a chat box never keeps the text typed to another agent", async () => {
  await open();
  await type($("#chat-one-lead footer textarea"), "for this lead");
  answers.list_agents = [agent("next-lead", "one", "lead")];
  await emit("hub-event", { type: "changed", projectId: "one" });
  assert.equal($("#chat-next-lead footer textarea").value, "");
});

test("Esc closes Settings, but first only leaves a long text", async () => {
  await open();
  await emit("show-settings");
  await click(button("Edit", [...document.querySelectorAll(".modal .setting-row")].find((r) => r.textContent.startsWith("About me"))));
  await React.act(async () => $(".modal .about-me").focus());
  await press($(".modal .about-me"), "Escape");
  assert.ok($(".modal"));
  await press(document.body, "Escape");
  assert.ok(!$(".modal"));
});

test("saving Settings keeps what a card allowed while it was open", async () => {
  await open();
  await emit("show-settings");
  answers.list_projects = [project("one", { approvals: { full: false, allowed: ["delete"] }, accountConnectors: true }), project("two")];
  await emit("hub-event", { type: "changed", projectId: "one" });
  // A tick of your own in the same list doesn't undo it either.
  await click($('[role="switch"][aria-label^="Send sound files"]'));
  await click(button("Save", $(".modal")));
  const { settings } = sent("update_project")[0][1];
  assert.deepEqual(settings.approvals.allowed, ["delete", "sendAudio"]);
  assert.equal(settings.accountConnectors, true);
});

test("Settings starts short: the rest is under Advanced", async () => {
  await open();
  await emit("show-settings");
  const advanced = $(".modal .advanced-settings");
  assert.ok(!advanced.open && ![...advanced.querySelectorAll("details")].some((d) => d.open));
  for (const words of ["Show me the plan first", "Stop an AI after", "About me", "Final check"]) assert.ok(advanced.textContent.includes(words), words);
  // What decides how much agents may do stays on the main page.
  const main = $(".modal").textContent.replace(advanced.textContent, "");
  assert.ok(main.includes("Before risky things") && main.includes("Only this project") && main.includes("Claude"));
  assert.ok(!main.includes("anywhere on your Mac"));
});

test("Settings shows what's looser than usual without opening anything", async () => {
  answers.list_projects = [project("one", { approvals: { full: false, allowed: ["delete"] }, sandbox: false })];
  await open();
  await emit("show-settings");
  const main = $(".modal").textContent.replace($(".modal .advanced-settings").textContent, "");
  assert.ok(main.includes("anywhere on your Mac") && main.includes("whatever you choose here"));
});

test("the whole Mac is only opened after a warning", async () => {
  await open();
  await emit("show-settings");
  const pick = async (value) => {
    await React.act(async () => {
      Object.getOwnPropertyDescriptor(dom.window.HTMLSelectElement.prototype, "value").set.call($('[aria-label="What agents can use"]'), value);
      $('[aria-label="What agents can use"]').dispatchEvent(new Event("change", { bubbles: true }));
    });
    await settle();
  };
  const now = () => $('[aria-label="What agents can use"]').value;
  await pick("mac");
  // Return keeps the safe choice.
  assert.equal(document.activeElement.textContent, "Keep only this project");
  assert.equal(now(), "project");
  await click(button("Keep only this project"));
  assert.ok(now() === "project" && !button("Allow my whole Mac"));
  await pick("mac");
  await click(button("Allow my whole Mac"));
  assert.equal(now(), "mac");
  await click(button("Save"));
  assert.equal(sent("update_project")[0][1].settings.sandbox, false);
});

test("choices that are gone show only where they were changed", async () => {
  await open();
  await emit("show-settings");
  for (const gone of ["Project report", "Claude account connectors", "Folders kept from agents", "newest version"]) assert.ok(!$(".modal").textContent.includes(gone), gone);
  await press(document.body, "Escape");
  answers.list_projects = [project("one", { finalChecker: { ...lead }, accountConnectors: true })];
  answers.protected_paths = [["/Users/me/Private"], []];
  answers.model_catalog = [{}, false];
  await React.act(async () => root.unmount());
  await open();
  await emit("show-settings");
  for (const kept of ["Claude account connectors", "/Users/me/Private", "newest version"]) assert.ok($(".modal").textContent.includes(kept), kept);
  await click($('[aria-label="Stop keeping: /Users/me/Private"]'));
  await click($('[aria-label="Change the final check\'s model"]'));
  await click(button("Pick for me"));
  await click(button("Save"));
  assert.deepEqual(sent("set_protected_paths")[0][1], { noChange: [], noAccess: [] });
  assert.equal(sent("update_project")[0][1].settings.finalChecker, null);
});

const addAi = () => $('[aria-label="Add an AI"]');
const door = (t) => click([...addAi().querySelectorAll(".ai-kinds button")].find((b) => b.textContent.startsWith(t)));

test("a free model on this Mac: found in Ollama or LM Studio, and Esc closes one window at a time", async () => {
  answers.endpoint_models = () => { throw "Nothing is answering at its address. Check that it's running, then try again."; };
  await open();
  await emit("show-settings");
  await click(button("+ Add an AI", $(".modal.settings")));
  assert.ok(button("Close", addAi()) && !button("Next", addAi()));
  await door("Use a free model");
  assert.match(addAi().querySelector("[role=alert]").textContent, /^Neither Ollama nor LM Studio is open/);
  answers.endpoint_models = ({ baseUrl }) => { if (baseUrl.includes("11434")) throw "Nothing is answering at its address."; return ["qwen3 8b"]; };
  await click(button("Try again", addAi()));
  assert.equal(addAi().querySelector("select").value, "lmstudio qwen3 8b");
  answers.test_other_ai = "ready";
  answers.save_other_ai = ({ ai }) => [ai];
  await click(button("Add", addAi()));
  const { ai } = sent("save_other_ai")[0][1];
  assert.deepEqual([ai.provider.baseUrl, ai.model, ai.name], ["http://localhost:1234/v1", "qwen3 8b", "qwen3 8b · LM Studio"]);
  assert.ok(!addAi() && $(".modal.settings"));
  await click(button("+ Add an AI", $(".modal.settings")));
  await press(document.body, "Escape");
  assert.ok(!addAi() && $(".modal.settings"));
});

test("an installed agent connects in one click, after a test", async () => {
  answers.found_agents = [{ name: "OpenCode", command: "/Users/me/my tools/opencode", args: ["acp"] }];
  answers.test_other_ai = () => { throw "It needs you to sign in first."; };
  answers.save_other_ai = ({ ai }) => [ai];
  await open();
  await click(button("+ Add an AI"));
  await door("Connect an agent");
  assert.equal(sent("test_other_ai").length, 0);
  await click(addAi().querySelector('[aria-label="Connect OpenCode"]'));
  assert.equal(sent("save_other_ai").length, 0);
  // Added anyway: the same one, not what's typed below it.
  await click(button("Add anyway", addAi()));
  assert.deepEqual(sent("save_other_ai")[0][1].ai.provider, { kind: "customAcp", command: "/Users/me/my tools/opencode", args: ["acp"] });
});

test("an agent whose program isn't installed can't be added anyway", async () => {
  answers.found_agents = [{ name: "OpenCode", command: "opencode", args: ["acp"] }];
  answers.test_other_ai = () => { throw '"opencode" wasn\'t found on this Mac. Install it first.'; };
  await open();
  await click(button("+ Add an AI"));
  await door("Connect an agent");
  await click(addAi().querySelector('[aria-label="Connect OpenCode"]'));
  assert.match(addAi().querySelector("[role=alert]").textContent, /wasn't found on this Mac/);
  assert.equal(button("Add anyway", addAi()), undefined);
});

test("an API key: the service, the key and a model", async () => {
  answers.endpoint_models = ["a/one", "b/two"];
  answers.test_other_ai = "ready";
  answers.save_other_ai = ({ ai }) => [ai];
  await open();
  await click(button("+ Add an AI"));
  await door("Use an API key");
  assert.ok(button("Add", addAi()).disabled);
  assert.ok(addAi().querySelector('[type=password]') && !addAi().querySelector('[placeholder="https://…/v1"]'));
  await click(button("Find its models", addAi()));
  assert.equal(addAi().querySelectorAll("select")[1].options.length, 3);
});

test("connecting an AI from Settings leaves Settings open behind it", async () => {
  answers.detect_providers = [...answers.detect_providers, { kind: "codex", label: "Codex", installed: false, signedIn: false, missing: null }];
  await open();
  await emit("show-settings");
  await click($('.modal.settings [aria-label="Connect ChatGPT"]'));
  assert.ok($(".modal.connect-ais"));
  await press(document.body, "Escape");
  assert.ok(!$(".modal.connect-ais") && $(".modal.settings"));
  // The fixes take the Connect window's place, over Settings too.
  await click($('.modal.settings [aria-label="Connect ChatGPT"]'));
  await emit("show-trouble");
  assert.ok(!$(".modal.connect-ais") && [...document.querySelectorAll(".modal")].at(-1).matches(".trouble"));
  await press(document.body, "Escape");
  assert.ok(!$(".modal.trouble") && $(".modal.settings"));
  await press(document.body, "Escape");
  assert.ok(!$(".modal"));
});

test("a lead on a model the tools list only later isn't shown as Other", async () => {
  const id = "claude-new-9";
  answers.list_projects = [project("one", { goal: "", lead: { ...lead, model: id } })];
  answers.model_catalog = async () => {
    await new Promise((r) => setTimeout(r, 60));
    return [{ claudeCode: [{ id, label: "New 9" }] }, true];
  };
  await open();
  await settle();
  await settle();
  assert.equal($('[aria-label="Lead model"]').value, id);
  assert.ok(!$(`[aria-label="Custom model id"]`));
});

test("typing past a listed model keeps the box open", async () => {
  answers.list_projects = [project("one", { goal: "", lead: { ...lead, model: "opus-next" } })];
  await open();
  const box = () => $('[aria-label="Custom model id"]');
  await type(box(), "opus");
  await settle();
  assert.ok(box());
});

test("Carry on isn't offered while the lead's plan waits for you", async () => {
  answers.list_projects = [project("one", { runActive: true })];
  answers.list_messages = [card("one-lead", "assign", "Split the work like this?")];
  await open();
  assert.ok(button("Stop run"));
  assert.ok(!button("Carry on"));
});

test("what you typed is there after a restart and after deleting another project", async () => {
  answers.list_projects = [project("one", { goal: "" })];
  answers.list_agents = [agent("one-lead", "one", "lead")];
  await open();
  await type($('[aria-label="The What"]'), "A poster");
  await type($('[aria-label^="Message"]'), "In blue");
  await React.act(async () => root.unmount());
  await open();
  assert.equal($('[aria-label="The What"]').value, "A poster");
  assert.equal($('[aria-label^="Message"]').value, "In blue");
});

test("an archived project can't be typed in or changed", async () => {
  answers.list_projects = [project("one", { archived: true })];
  answers.list_messages = [card("one-lead", "question", "Which one?")];
  await open();
  assert.ok(!$('[aria-label^="Message"]'));
  assert.ok(!$('[aria-label="Attach files"]'));
  assert.ok(!$(".need-card"));
  assert.ok(!button("Edit"));
  assert.ok(!button("Change lead"));
  assert.ok(!$('[aria-label="Lead model"]'));
});

test("archived projects are in sight and come back with one click", async () => {
  const all = [project("one"), ...["a", "b", "c", "d", "e", "f", "g"].map((id) => project(id, { archived: true }))];
  answers.list_projects = () => all;
  answers.set_archived = ({ projectId, on }) => void (all.find((p) => p.id === projectId).settings.archived = on);
  await open();
  const rows = () => [...document.querySelectorAll(".archived-list .project")].map((b) => b.textContent).join("");
  assert.equal(rows(), "abcde");
  await click(button("Show all 7"));
  assert.equal(rows(), "abcdefg");
  // The open project keeps its row when the list is short again.
  await click(button("g", $(".archived-list")));
  await click(button("Show fewer"));
  assert.equal(rows(), "abcdeg");
  await click($('[aria-label="Unarchive b"]'));
  assert.deepEqual(sent("set_archived")[0][1], { projectId: "b", on: false });
  assert.equal(rows(), "acdefg");
  assert.match($('[role="status"]').textContent, /b is back under Projects/);
  // The button on the open project's own page does the same.
  await click(button("Unarchive", $(".archived-banner")));
  assert.equal(rows(), "acdef");
  assert.ok(!$(".archived-banner"));
});

test("Projects and Archived close in one click and stay that way", async () => {
  answers.list_projects = [project("one"), project("two"), project("old", { archived: true })];
  await open();
  const heading = (t) => [...document.querySelectorAll(".side-heading")].find((b) => b.textContent.startsWith(t));
  const rows = () => [...document.querySelectorAll(".sidebar .project")].map((b) => b.textContent).join(" ");
  assert.equal(rows(), "one two old");
  await click(heading("Projects"));
  assert.equal(rows(), "old");
  assert.equal(heading("Projects").textContent, "Projects2");
  // The + works while the list is closed.
  await click($('[aria-label="New project"]'));
  assert.ok($('[placeholder="Project name"]') && rows() === "old");
  await click($('[aria-label="Cancel new project"]'));
  await click(heading("Archived"));
  await React.act(async () => root.unmount());
  await open();
  assert.equal(rows(), "");
  await click(heading("Archived"));
  assert.equal(rows(), "old");
});

test("an added AI on this Mac says when it isn't running", async () => {
  answers.other_ais = [{ id: "a", name: "Local", provider: { kind: "openAiCompatible", baseUrl: "http://localhost:11434/v1" }, model: "m", goodFor: "", hasKey: false }];
  answers.endpoint_models = () => { throw "Nothing is answering at its address. Check that it's running, then try again."; };
  await open();
  const row = () => $(".conn-row.other-ai").textContent;
  assert.equal(row(), "LocalNot running");
  answers.endpoint_models = ["m"];
  await React.act(async () => window.dispatchEvent(new Event("focus")));
  await settle();
  assert.equal(row(), "LocalReady");
});

test("the wall label follows a turn that is over at once, and goes when the agent stops", async () => {
  await open();
  const id = "one-lead";
  const status = (s) => emit("hub-event", { type: "agentStatus", agentId: id, status: s });
  assert.ok(!$(".wall-tag"));
  answers.agent_walls = { [id]: true };
  await status("idle");
  assert.match($(".wall-tag").textContent, /Walled in/);
  answers.agent_walls = {};
  await status("stopped");
  assert.ok(!$(".wall-tag"));
});

test("the page says when the Mac is offline", async () => {
  await open();
  const net = async (on) => {
    Object.defineProperty(navigator, "onLine", { value: on, configurable: true });
    await React.act(async () => window.dispatchEvent(new Event(on ? "online" : "offline")));
  };
  await net(false);
  assert.match(document.body.textContent, /This Mac is offline/);
  await net(true);
  assert.doesNotMatch(document.body.textContent, /This Mac is offline/);
});

test("a cancelled folder picker keeps the project's name", async () => {
  await open();
  assert.ok(!button("+ New project"));
  await click($('[aria-label="New project"]'));
  await type($('[placeholder="Project name"]'), "Poster");
  await click(button("Choose folder…"));
  assert.equal($('[placeholder="Project name"]').value, "Poster");
});

test("a project folder can be chosen without typing a name", async () => {
  await open();
  await click($('[aria-label="New project"]'));
  const field = $('[placeholder="Project name"]');
  const choose = button("Choose folder…");
  // As in the Mac's web view: a press takes the focus from the field unless
  // the page prevents it, and gives it to nothing.
  await React.act(async () => {
    if (choose.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }))) field.blur();
  });
  assert.ok(choose.isConnected);
  answers["plugin:dialog|open"] = "/p/Songs";
  answers.is_project_folder = false;
  answers.open_existing = project("one");
  await click(choose);
  await settle();
  assert.equal(sent("open_existing")[0][1].folder, "/p/Songs");
  // Clicking elsewhere still closes an empty one.
  await click($('[aria-label="New project"]'));
  await React.act(async () => $('[placeholder="Project name"]').blur());
  assert.ok(!$('[placeholder="Project name"]'));
});

test("with no projects yet, a full button makes the first one", async () => {
  answers.list_projects = [];
  await open();
  await click(button("+ New project"));
  assert.ok($('[placeholder="Project name"]'));
});

test("Esc closes a project's menu", async () => {
  await open();
  await React.act(async () => $(".project").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true })));
  assert.ok($(".ctx-menu"));
  await press(document.body, "Escape");
  assert.ok(!$(".ctx-menu"));
});

test("the strip that moves the window is above dialogs", () => {
  const z = (rule) => Number(new RegExp(`\\n${rule.replace(".", "\\.")} \\{[^}]*z-index: (\\d+)`).exec(css)?.[1]);
  // The strip that moves the window stays on top of the dialog's backdrop.
  assert.ok(z(".drag-strip") > z(".modal-backdrop"));
});

const leadError = { id: "m-err", projectId: "one", agentId: "one-lead", text: "Error: Claude Code needs you to sign in again.", createdAt: "2026-01-01T00:00:00Z", kind: { type: "system" } };

test("a lead that stopped with an error offers another lead and the fixes", async () => {
  answers.list_messages = ({ projectId }) => (projectId === "one" ? [leadError] : []);
  answers.update_project = (a) => {
    // The hub says so in the chat, after the error.
    answers.list_messages = () => [leadError, { ...leadError, id: "m-set", text: "Settings changed (role: Lead). A new session starts with the next message.", createdAt: "2026-01-01T00:01:00Z" }];
    const saved = { ...project("one"), settings: a.settings };
    answers.list_projects = [saved, project("two")];
    return saved;
  };
  await open();
  const bar = () => $("#chat-one-lead .lead-failed");
  // From a collapsed column too: it opens on the list of models.
  await click($("#chat-one-lead [aria-label='Collapse chat']"));
  await click(button("Change lead", bar()));
  await settle();
  const pick = $("[aria-label='Lead provider']");
  assert.equal(document.activeElement, pick);
  await React.act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(pick), "value").set.call(pick, "codex");
    pick.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await settle();
  assert.equal(sent("update_project")[0][1].settings.lead.provider.kind, "codex");
  assert.match(bar().textContent, /Send your message again/);
  await click(button("Something not working?", bar()));
  assert.ok($(".modal.trouble"));
});

test("Ask Help answers, and a question the AI couldn't answer comes back", async () => {
  let works = false;
  answers.help_ask = () => (works ? { text: "Press Sign in.", by: "Codex", failed: null } : { text: null, by: "Codex", failed: "timed out" });
  await open();
  await click(button("Ask Help"));
  assert.equal(document.activeElement, $(".help-box textarea"));
  assert.ok(document.querySelectorAll(".trouble details").length > 4);
  await type($(".help-box textarea"), "Why?");
  await click(button("Ask"));
  assert.match($(".help-failed").textContent, /Codex couldn't answer.*timed out/);
  assert.equal($(".help-box textarea").value, "Why?");
  works = true;
  await click(button("Ask"));
  assert.ok(!$(".help-failed"));
  // Closing the page keeps the chat.
  await click(button("Done"));
  await emit("show-trouble");
  assert.match($(".help-log").textContent, /Why\?.*Help · Codex.*Press Sign in\./);
});

test("Disconnect asks first, names the run it stops, and signs out only when ticked", async () => {
  const codex = { kind: "codex", label: "Codex", installed: true, signedIn: true, missing: null, disconnected: false };
  answers.detect_providers = [...answers.detect_providers, codex];
  answers.runs_on_ai = ["Garden site"];
  answers.disconnect_ai = null;
  await open();
  await click($('[aria-label^="Codex is ready"]'));
  await click($('.connect-ais [aria-label="Disconnect ChatGPT"]'));
  await settle();
  assert.match($(".modal.confirm").textContent, /stops the run in Garden site/);
  // Esc closes the question only.
  await press(document.body, "Escape");
  assert.ok(!$(".modal.confirm") && $(".connect-ais"));
  assert.equal(sent("disconnect_ai").length, 0);

  await click($('.connect-ais [aria-label="Disconnect ChatGPT"]'));
  await settle();
  answers.detect_providers = [answers.detect_providers[0], { ...codex, signedIn: null, disconnected: true }];
  await click(button("Disconnect", $(".modal.confirm")));
  await settle();
  assert.deepEqual(sent("disconnect_ai")[0][1], { kind: "codex", signOut: false });
  assert.ok(!$(".modal.confirm"));
  assert.ok($('.connect-ais [aria-label="Connect ChatGPT"]'));
  assert.match($(".connect-ais").textContent, /You disconnected it/);

  // Signing out didn't work: you're told, and it stays disconnected.
  await click($('.connect-ais [aria-label="Disconnect Claude"]'));
  await settle();
  await click($(".modal.confirm input"));
  answers.disconnect_ai = () => Promise.reject("Claude Code is disconnected from this app, but signing out didn't work");
  await click(button("Disconnect", $(".modal.confirm")));
  await settle();
  assert.equal(sent("disconnect_ai")[1][1].signOut, true);
  assert.match($(".modal.confirm .error").textContent, /signing out didn't work/);
});

test("Ask Help goes only to the AI you picked", async () => {
  const plan = (kind, label, signedIn = true) => ({ kind, label, installed: true, signedIn, missing: null });
  answers.detect_providers = [plan("claudeCode", "Claude Code"), plan("codex", "Codex"), plan("grok", "Grok Build", false)];
  answers.help_ask = { text: null, by: "Codex", failed: "timed out" };
  await open();
  await click(button("Ask Help"));
  const pick = () => $(".help-ai > select");
  // Only the ones that can answer; the first until you pick.
  assert.deepEqual([...pick().options].map((o) => o.textContent), ["Claude Code", "Codex"]);
  assert.equal(pick().value, "claudeCode");
  await React.act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(pick()), "value").set.call(pick(), "codex");
    pick().dispatchEvent(new Event("change", { bubbles: true }));
  });
  await type($(".help-box textarea"), "Why?");
  await click(button("Ask"));
  assert.deepEqual(sent("help_ask").map(([, a]) => [a.ai, a.model]), [["codex", null]]);
  // A model picked for it is kept for it, and goes along.
  const model = () => $("[aria-label='Model that answers']");
  assert.equal(model().options[0].textContent, "Automatic");
  const id = model().options[1].value;
  await React.act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(model()), "value").set.call(model(), id);
    model().dispatchEvent(new Event("change", { bubbles: true }));
  });
  await click(button("Ask"));
  assert.equal(sent("help_ask").at(-1)[1].model, id);
  assert.deepEqual(JSON.parse(localStorage.getItem("helpModels")), { codex: id });
  await click(button("Done"));
  // Yours is signed out now: you pick again, nothing else answers for it.
  answers.detect_providers = [plan("claudeCode", "Claude Code"), plan("codex", "Codex", false)];
  await click($("[aria-label='Check again']"));
  await settle();
  await click(button("Ask Help"));
  assert.equal(pick().value, "");
  assert.ok(button("Ask").disabled);
});

test("the AI you asked first stays yours when it can't answer", async () => {
  const plan = (kind, label, signedIn = true) => ({ kind, label, installed: true, signedIn, missing: null });
  answers.detect_providers = [plan("claudeCode", "Claude Code"), plan("codex", "Codex")];
  await open();
  await click(button("Ask Help"));
  await type($(".help-box textarea"), "Why?");
  // You never picked; it was the first. It turns out to be signed out.
  answers.help_ask = { text: null, by: "Claude Code", failed: "It's signed out. Look under Connections." };
  answers.detect_providers = [plan("claudeCode", "Claude Code", false), plan("codex", "Codex")];
  await click(button("Ask"));
  await settle();
  assert.match($(".help-failed").textContent, /Claude Code couldn't answer/);
  assert.equal($(".help-ai > select").value, "");
  assert.ok(button("Ask").disabled);
  assert.equal(sent("help_ask").length, 1);
});

test("a newer connector is offered, and an update that fails says so", async () => {
  answers.connector_updates = [{ kind: "claudeCode", from: "0.1.0", to: "0.2.0" }];
  await open();
  answers.update_connector = () => Promise.reject("The newer connector didn't work here");
  await click(button("Update"));
  assert.match($(".error").textContent, /didn't work here/);
  answers.update_connector = null;
  answers.connector_updates = [];
  await click(button("Update"));
  assert.deepEqual(sent("update_connector").map(([, a]) => a.kind), ["claudeCode", "claudeCode"]);
  assert.ok(!button("Update"));
});

test("adding an AI is optional: Next moves on without one", async () => {
  await open();
  await click(button("+ Add an AI"));
  const dialog = () => $('[aria-label="Add an AI"]');
  assert.match(dialog().querySelector("h2").textContent, /optional/);
  assert.equal(button("Cancel", dialog()), undefined);
  // Once one is picked there's something to cancel, until you go back.
  await click([...dialog().querySelectorAll(".ai-kinds button")].find((b) => b.textContent.startsWith("Use an API key")));
  assert.ok(button("Cancel", dialog()));
  assert.equal(button("Next", dialog()), undefined);
  await click(button("Back", dialog()));
  await click(button("Next", dialog()));
  assert.equal(dialog(), null);
  assert.ok(!calls.some(([cmd]) => /save_other_ai|test_other_ai/.test(cmd)));
});

test("with no AI connected the fixes still open, and lead to Connect", async () => {
  answers.list_projects = [];
  answers.detect_providers = [{ kind: "claudeCode", label: "Claude Code", installed: false, signedIn: null, missing: null }];
  await open();
  // The welcome is open; the page takes its place.
  assert.ok($(".connect-ais"));
  await emit("show-trouble");
  assert.ok(!$(".connect-ais") && $(".trouble details"));
  assert.ok(!$(".help-box"));
  await click(button("Connect an AI"));
  assert.ok($(".connect-ais") && !$(".trouble"));
});

test("with Blur off the page keeps enough colour to read its words", async () => {
  const seeThrough = async (blur) => {
    localStorage.setItem("windowLook", JSON.stringify({ level: 100, blur }));
    answers.set_window_look = true; // macOS 26: only the page's background is clear
    const { applyLook, loadLook } = await vite.ssrLoadModule("/src/components/Appearance.tsx");
    await React.act(async () => applyLook(loadLook()));
    await React.act(async () => {});
    const page = document.documentElement;
    return [page.style.getPropertyValue("--ex-see-through"), page.classList.contains("sharp")];
  };
  await open();
  assert.deepEqual(await seeThrough(true), ["1", false]);
  assert.deepEqual(await seeThrough(false), ["0.5", true]);
});

test("model lists show only the newest of each family, plus the one in use", async () => {
  const { applyCatalog, latestModels } = await vite.ssrLoadModule("/src/modelCatalog.ts");
  const { MODEL_SUGGESTIONS } = await vite.ssrLoadModule("/src/types.ts");
  const before = { ...MODEL_SUGGESTIONS };
  const list = (kind, models, picked) => {
    applyCatalog({ [kind]: models.map(([id, label = id]) => ({ id, label })) });
    return latestModels(kind, picked).map((m) => m.id);
  };
  try {
    assert.deepEqual(latestModels("codex").map((m) => m.id), ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna"]);
    assert.equal(latestModels("antigravity").length, MODEL_SUGGESTIONS.antigravity.length);
    const claude = [["claude-fable-5-2[1m]", "Fable 5.2 · most capable"], ["opus", "Opus 5.6 · everyday"], ["opus[1m]", "Opus 5.6 (1M context)"], ["claude-opus-5-5", "Opus 5.5"], ["claude-opus-4-8", "Claude Opus 4.8 · legacy"], ["haiku", "Haiku"], ["claude-haiku-4-5-20251001", "Haiku 4.5"], ["claude-fable-5", "Fable 5"]];
    assert.deepEqual(list("claudeCode", claude), ["claude-fable-5-2[1m]", "opus", "opus[1m]", "haiku"]);
    assert.deepEqual(list("claudeCode", claude, "claude-opus-5-5"), ["claude-fable-5-2[1m]", "opus", "opus[1m]", "claude-opus-5-5", "haiku"]);
    // The tools' own lists on 2026-12-27.
    const claudeNow = [["opus", "Opus 5.6 · For complex work"], ["claude-opus-5-5", "Opus 5.5 · For complex work"], ["fable", "Fable 5.2 · For your toughest challenges"], ["sonnet", "Sonnet 5.6"], ["claude-sonnet-5-5", "Sonnet 5.5"], ["haiku", "Haiku 5.5"], ["claude-fable-5-1", "Fable 5.1"], ["claude-haiku-4-5-20251001", "Haiku 4.5"], ["claude-sonnet-5", "Sonnet 5"], ["claude-opus-5", "Opus 5"], ["claude-fable-5", "Fable 5"], ["claude-opus-4-8", "Opus 4.8"]];
    assert.deepEqual(list("claudeCode", claudeNow), ["opus", "fable", "sonnet", "haiku"]);
    const codexNow = [["gpt-6.3-astra", "6.3 Astra"], ["gpt-6.2-astra", "6.2 Astra"], ["gpt-6.2-sol", "6.2 Sol"], ["gpt-6.1-terra", "6.1 Terra"], ["gpt-6.1-sol", "6.1 Sol"], ["gpt-6-astra", "6 Astra"], ["gpt-6-luna", "6 Luna"], ["gpt-5.6-luna", "5.6 Luna"]];
    assert.deepEqual(list("codex", codexNow), ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna"]);
    const geminiNow = [["gemini-4-neon", "Gemini Neon"], ["gemini-4-carbon", "Gemini Carbon"], ["gemini-helium", "Gemini Helium"], ["gemini-4-hydrogen", "Gemini Hydrogen"], ["gemini-pro-orchestrator-neon", "Orchestrator (Neon)"], ["gemini-pro-orchestrator", "Orchestrator (Carbon)"], ["claude-opus-5-5", "Claude Opus 5.5"], ["claude-sonnet-5-5", "Claude Sonnet 5.5"]];
    assert.equal(list("antigravity", geminiNow).length, 8);
    // A short id can lag behind; the 1M version of the same model stays.
    assert.deepEqual(list("claudeCode", [["opus", "Opus 5.5"], ["claude-opus-5-6", "Opus 5.6"], ["claude-fable-5-2[1m]", "Fable 5.2 (1M context)"], ["fable", "Fable 5.2"], ["claude-fable-5-2", "Fable 5.2"]]), ["claude-opus-5-6", "claude-fable-5-2[1m]", "fable"]);
    // A new version needs no app update; a preview shows only while it's ahead.
    assert.deepEqual(list("claudeCode", [["opus", "Opus 6"], ["claude-opus-5-6", "Opus 5.6"]]), ["opus"]);
    assert.deepEqual(list("codex", [["gpt-6.10-astra"], ["gpt-6.9-astra"], ["gpt-7-astra-preview"], ["gpt-6.4-sol-preview"], ["gpt-6.4-sol"], ["gpt-6.4-sol-mini"]]), ["gpt-6.10-astra", "gpt-7-astra-preview", "gpt-6.4-sol", "gpt-6.4-sol-mini"]);
    assert.deepEqual(list("antigravity", [["gemini-4-neon", "Gemini 4 Neon (High)"], ["gemini-4-neon-low", "Gemini 4 Neon (Low)"], ["gemini-3.1-neon", "Gemini 3.1 Neon"], ["gemini-helium", "Gemini Helium"]]), ["gemini-4-neon", "gemini-4-neon-low", "gemini-helium"]);
  } finally {
    Object.assign(MODEL_SUGGESTIONS, before);
  }
});

test("an older model already picked stays picked", async () => {
  answers.model_catalog = [{ claudeCode: [{ id: "opus", label: "Opus 5.6 · everyday" }, { id: "claude-opus-5-5", label: "Opus 5.5" }, { id: "claude-opus-5", label: "Opus 5" }] }, true];
  const old = project("one");
  old.settings.lead = { ...lead, model: "claude-opus-5-5" };
  answers.list_projects = [old];
  await open();
  await click(button("Change lead"));
  const select = [...document.querySelectorAll("select")].find((s) => /model$/i.test(s.getAttribute("aria-label") ?? ""));
  assert.equal(select.value, "claude-opus-5-5");
  assert.deepEqual([...select.options].map((o) => o.textContent), ["Opus 5.6 · everyday", "Opus 5.5", "Other…"]);
});

test("the closed model box shows only the name; every row of the list says what it's for", async () => {
  answers.model_catalog = [{ claudeCode: [{ id: "opus", label: "Opus 5.6 · for complex work" }, { id: "haiku", label: "Haiku 5.5 · quick answers" }], antigravity: [{ id: "carbon", label: "Gemini 4 Carbon (no XHigh)" }] }, true];
  answers.list_projects = [project("one", { goal: "", lead: { ...lead, model: "opus" } }), project("two", { goal: "", lead: { ...lead, provider: { kind: "antigravity" }, model: "carbon" } })];
  await open();
  const list = $('[aria-label="Lead model"]');
  assert.deepEqual([...list.options].map((o) => o.textContent), ["Opus 5.6 · for complex work", "Haiku 5.5 · quick answers", "Other…"]);
  assert.equal($(".model-face").selectedOptions[0].textContent, "Opus 5.6");
  await React.act(async () => {
    list.value = "__other__";
    list.dispatchEvent(new window.Event("change", { bubbles: true }));
  });
  assert.equal($(".model-face").selectedOptions[0].textContent, "Other…");
  await click([...document.querySelectorAll(".project")].at(-1));
  assert.equal($(".model-face").selectedOptions[0].textContent, "Gemini 4 Carbon…");
});

test("a model typed under Other is saved once, when you're done typing", async () => {
  answers.list_projects = [project("one", { goal: "", lead: { ...lead, model: "odd-1" } })];
  const saves = [];
  answers.update_project = ({ settings }) => void saves.push(settings.lead.model);
  await open();
  const box = $('[aria-label="Custom model id"]');
  await React.act(async () => box.focus());
  await type(box, "odd-");
  await type(box, " odd-2 ");
  assert.equal(box.value, " odd-2 ");
  assert.deepEqual(saves, []);
  await press(box, "Enter");
  assert.deepEqual(saves, ["odd-2"]);
  assert.equal(box.value, " odd-2 ");
  await React.act(async () => box.blur());
  assert.deepEqual(saves, ["odd-2"]);
  await type(box, "odd-3");
  await React.act(async () => (box.focus(), box.blur()));
  assert.deepEqual(saves, ["odd-2", "odd-3"]);
});

test("a model saved under another id shows as the listed one", async () => {
  answers.model_catalog = [{ claudeCode: [{ id: "opus", label: "Opus 5.6" }, { id: "fable", label: "Fable 5.2 · toughest" }] }, true];
  const p = project("one");
  p.settings.lead = { ...lead, model: "claude-fable-5-2[1m]" };
  answers.list_projects = [p];
  await open();
  await click(button("Change lead"));
  const select = [...document.querySelectorAll("select")].find((s) => /model$/i.test(s.getAttribute("aria-label") ?? ""));
  assert.equal(select.value, "fable");
  assert.ok(!$('[aria-label="Custom model id"]'));
});

const said = (id, text) => ({ id, projectId: "one", agentId: "one-lead", text, createdAt: "2026-01-01T00:00:00Z", kind: { type: "user" } });
// The What has an Edit button of its own.
const editButton = () => $('#chat-one-lead button[aria-label="Edit your last message"]');
const editBox = () => $("#chat-one-lead .edit-bubble textarea");
const correction = "Correction: this replaces the owner's earlier message “Use thre pages”.\n\n";

test("your last message can be edited in its bubble; the agent gets it as a correction", async () => {
  answers.list_messages = [said("m1", "Make it blue"), said("m2", "Use thre pages")];
  await open();
  const chat = () => $("#chat-one-lead");
  const box = () => chat().querySelector("footer textarea");
  assert.equal([...chat().querySelectorAll(".msg.user button")].length, 1, "only the last one offers it");
  await type(box(), "half typed");
  await click(editButton());
  assert.equal(editBox().value, "Use thre pages");
  assert.equal(document.activeElement, editBox());
  assert.ok(button("Cancel", $(".edit-bubble")) && button("Send edit", $(".edit-bubble")), "both buttons sit under it");
  // Cancel, Esc, and sending it unchanged send nothing.
  await type(editBox(), "Something else");
  await click(button("Cancel", chat()));
  assert.ok(!editBox());
  await click(editButton());
  await press(editBox(), "Escape");
  assert.ok(!editBox());
  await click(editButton());
  assert.equal(editBox().value, "Use thre pages");
  await click(button("Send edit", chat()));
  assert.ok(!editBox() && !calls.some(([cmd]) => cmd === "send_message"));

  await click(editButton());
  await type(editBox(), "Use three pages");
  answers.send_message = () => Promise.reject("no");
  await click(button("Send edit", chat()));
  assert.equal(editBox().value, "Use three pages", "not sent: still there");
  answers.send_message = null;
  calls = [];
  await press(editBox(), "Enter");
  assert.equal(calls.find(([cmd]) => cmd === "send_message")[1].text, correction + "Use three pages");
  assert.ok(!editBox());
  assert.equal(box().value, "half typed", "the box below isn't touched");
  assert.ok(!$(".coach"), "a correction isn't a repeated instruction");
});

test("an edited message shows without the line for the agent, and marks the one it replaced", async () => {
  answers.list_messages = [said("m1", "Use thre pages"), said("m2", correction + "Use three pages")];
  await open();
  const [old, now] = document.querySelectorAll("#chat-one-lead .msg.user");
  assert.ok(old.classList.contains("replaced") && /Replaced/.test(old.textContent));
  assert.equal(now.querySelector(".bubble").textContent, "Use three pages");
  assert.match(now.textContent, /Edited/);
  await click(editButton());
  assert.equal(editBox().value, "Use three pages");
});

test("an edit survives a restart, and a What change isn't editable", async () => {
  answers.list_messages = [said("m1", "Use thre pages")];
  await open();
  await click(editButton());
  await type(editBox(), "Use three");
  await React.act(async () => root.unmount());
  await open();
  assert.equal(editBox().value, "Use three");
  assert.notEqual(document.activeElement, editBox(), "opening the project doesn't type into it");
  await React.act(async () => root.unmount());
  answers.list_messages = [said("m1", "Use thre pages"), said("m2", "The owner changed the What (decision note: x).")];
  localStorage.clear();
  await open();
  assert.ok(!editButton());
});

test("an edit goes on while the agent works and other messages come in", async () => {
  answers.list_messages = [said("m1", "Use thre pages")];
  answers.agent_statuses = { "one-lead": "working" };
  await open();
  const chat = $("#chat-one-lead");
  await click(editButton());
  await type(editBox(), "Use three pages");
  await emit("hub-event", { type: "message", message: said("m2", "Yes, go on") });
  assert.match(chat.textContent, /Yes, go on/);
  assert.ok(!editButton(), "one edit at a time");
  assert.ok(button("Stop", chat), "the agent can still be stopped");
  // The box below sends an ordinary message meanwhile.
  await type(chat.querySelector("footer textarea"), "And hurry");
  await press(chat.querySelector("footer textarea"), "Enter");
  await click(button("Send edit", chat));
  assert.deepEqual(sent("send_message").map(([, a]) => a.text), ["And hurry", correction + "Use three pages"]);
  assert.ok(editButton(), "the newest one can be edited next");
});

test("⌘+, ⌘− and ⌘0 zoom the page, and it stays that way", async () => {
  await open();
  const zoom = () => document.documentElement.style.getPropertyValue("--zoom");
  const plus = (metaKey, how = { key: "+" }) => React.act(async () => window.dispatchEvent(new KeyboardEvent("keydown", { ...how, metaKey, bubbles: true, cancelable: true })));
  await emit("zoom", 1);
  assert.equal(zoom(), "1.1");
  await plus(true);
  assert.equal(zoom(), "1.25");
  await plus(false);
  assert.equal(zoom(), "1.25", "typing a plus doesn't zoom");
  await plus(true, { key: "=" });
  assert.equal(zoom(), "1.25", "⌘= is the menu's");
  await plus(true, { key: "=", shiftKey: true });
  assert.equal(zoom(), "1.5", "⌘⇧= as macOS reports it");
  for (let i = 0; i < 9; i++) await emit("zoom", 1);
  assert.equal(zoom(), "1.5", "it ends somewhere");
  assert.equal(localStorage.getItem("zoom"), "1.5");
  // The project menu opens where you clicked.
  await React.act(async () => $(".project").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 150, clientY: 300 })));
  assert.equal($(".ctx-menu").style.left, "100px");
  for (let i = 0; i < 9; i++) await emit("zoom", -1);
  assert.equal(zoom(), "0.8");
  await emit("zoom", 0);
  assert.equal(zoom(), "1");
});

test("Grok has its own plan card, with a link when it gives no number", async () => {
  answers.plan_limits = [
    limits("codex", "Codex · ChatGPT plan", [{ name: "Weekly", usedPercent: 10, resetsAt: null }]),
    limits("grok", "Grok Build · Grok plan", [], { note: "Grok didn't say how much of your plan is used.", checkUrl: "https://grok.com/?_s=usage" }),
  ];
  await open();
  await click($(".usage-pill"));
  await click($('[aria-label="Next plan"]'));
  const card = $(".plan-slot:not([inert])");
  assert.match(card.textContent, /Grok Build.*didn't say/);
  assert.equal(card.querySelector('[role="meter"]'), null, "no number, no bar");
  await click(button("Check plan usage ↗", card));
  assert.deepEqual(calls.at(-1), ["open_usage_page", { provider: "grok" }]);
});
