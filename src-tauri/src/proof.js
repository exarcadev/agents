// Run by proof.rs inside the page. Writes one JSON file of results.
(async () => {
  const T = window.__TAURI_INTERNALS__;
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const out = {};
  const check = async (name, f) => {
    try {
      out[name] = await Promise.race([f(), wait(20000).then(() => "TIMED OUT")]);
    } catch (e) {
      out[name] = "FAILED: " + (e && e.message ? e.message : String(e));
    }
  };
  const on = (event, f) => T.invoke("plugin:event|listen", { event, target: { kind: "Any" }, handler: T.transformCallback(f) });
  const times = async (n, f) => {
    const all = [];
    for (let i = 0; i < n; i++) {
      const t = performance.now();
      await f(i);
      all.push(performance.now() - t);
    }
    all.sort((a, b) => a - b);
    const at = (q) => +all[Math.min(n - 1, Math.floor(n * q))].toFixed(2);
    return { median_ms: at(0.5), p95_ms: at(0.95), max_ms: at(1) };
  };

  await check("page", async () => ({
    origin: location.origin,
    secure: isSecureContext,
    size: [innerWidth, innerHeight, devicePixelRatio],
    background: getComputedStyle(document.documentElement).backgroundColor,
    agent: navigator.userAgent,
    fonts: [...document.fonts].filter((f) => f.status === "loaded").length,
  }));
  await check("clear_page", () => T.invoke("set_window_look", { opacity: 1, blur: true, back: "#1d1d1f", light: false }));
  await check("call_small", () => times(500, () => T.invoke("proof_mark")));
  await check("call_1MB", async () => {
    const text = "aé\u{1F600}\"\\".repeat(130000);
    let same = true;
    const t = await times(20, async () => { same = same && (await T.invoke("proof_echo", { text })) === text; });
    return { ...t, same };
  });
  await check("calls_at_once", async () => {
    const got = await Promise.all([...Array(300).keys()].map((i) => T.invoke("proof_echo", { text: String(i) })));
    return got.every((v, i) => v === String(i));
  });
  await check("command_error", () => T.invoke("open_note", { projectId: "nope", id: "x" }).then(() => "no error", () => "error arrives"));
  await check("events", async () => {
    const got = [];
    await on("proof-burst", (e) => got.push(e.payload));
    const t = performance.now();
    await T.invoke("proof_burst", { count: 3000 });
    while (got.length < 3000 && performance.now() - t < 15000) await wait(5);
    return { got: got.length, in_order: got.every((v, i) => v === i), ms: Math.round(performance.now() - t) };
  });

  // The link must refuse anything that isn't the app's own page and key.
  const marks = () => T.invoke("proof_mark");
  await check("refuses_call_without_key", async () => {
    const before = await marks();
    const answer = await fetch("ipc://localhost/proof_mark", { method: "POST", body: "{}", headers: { "Content-Type": "application/json" } }).then((r) => r.status, (e) => "refused: " + e.message);
    window.ipc.postMessage(JSON.stringify({ cmd: "proof_mark", callback: 1, error: 2, payload: {} }));
    await wait(300);
    return { answer, blocked: (await marks()) === before + 1 };
  });
  await check("refuses_other_frames", async () => {
    const before = await marks();
    const said = new Promise((r) => addEventListener("message", (e) => e.data && e.data.frame && r(e.data.frame), { once: true }));
    const f = document.createElement("iframe");
    f.sandbox = "allow-scripts";
    f.srcdoc = `<script>(async()=>{const o={internals:typeof window.__TAURI_INTERNALS__,ipc:typeof window.ipc};
      try{window.webkit.messageHandlers.ipc.postMessage(JSON.stringify({cmd:"proof_mark",callback:1,error:2,payload:{}}));o.post="sent"}catch(e){o.post="refused"}
      try{o.fetch=(await fetch("ipc://localhost/proof_mark",{method:"POST",body:"{}"})).status}catch(e){o.fetch="refused"}
      parent.postMessage({frame:o},"*")})()<\/script>`;
    document.body.append(f);
    const frame = await Promise.race([said, wait(4000).then(() => "nothing")]);
    await wait(300);
    f.remove();
    return { frame, blocked: (await marks()) === before + 1 };
  });
  await check("no_new_windows", async () => window.open("https://example.com") === null);
  // Only in the new page, which refuses: the older one makes macOS ask.
  await check("microphone", async () => !out.clear_page ? "not tried" : document.hidden ? "window not in view" : (navigator.mediaDevices ? navigator.mediaDevices.getUserMedia({ audio: true }).then((s) => (s.getTracks().forEach((t) => t.stop()), "allowed"), (e) => e.name) : "not offered"));
  await check("storage", async () => {
    const n = 1 + Number(localStorage.getItem("proofRuns") ?? 0);
    localStorage.setItem("proofRuns", String(n));
    return "run " + n;
  });

  // Real click and keys, through the window.
  await check("click_and_keys", async () => {
    const box = document.createElement("div");
    box.style.cssText = "position:fixed;left:300px;top:200px;z-index:9999;background:#222;padding:20px";
    box.innerHTML = '<input id="p1"><button id="p2">two</button><a id="p3" href="#x">three</a><input id="p4">';
    document.body.append(box);
    const seen = [];
    let settings = 0;
    await on("show-settings", () => settings++);
    box.addEventListener("focusin", (e) => seen.push(e.target.id));
    const r = box.querySelector("#p1").getBoundingClientRect();
    await T.invoke("proof_keys", { click: [r.left + 20, r.top + r.height / 2], keys: ["a", "tab", "tab", "tab"] });
    await wait(800);
    const typed = box.querySelector("#p1").value;
    await T.invoke("proof_keys", { click: null, keys: ["cmd+,"] });
    await wait(800);
    box.remove();
    return { focus_order: seen, typed, settings_shortcut: settings, in_view: !document.hidden, has_focus: document.hasFocus() };
  });

  await check("sample_project", async () => {
    if ((await T.invoke("list_projects")).length) return "kept";
    await T.invoke("create_project", { name: "Sample project", folder: "/tmp/exarca-clear-proof-folder" });
    return "made";
  });
  await check("frames", async () => {
    if (document.hidden) return "window not in view";
    const pad = document.createElement("div");
    pad.style.cssText = "position:fixed;inset:80px;overflow:auto;z-index:9999;background:rgba(20,20,22,.4)";
    pad.innerHTML = "<p>Some text to scroll over the glass, long enough to wrap once or twice in the pane.</p>".repeat(800);
    document.body.append(pad);
    const gaps = [];
    let last = await new Promise(requestAnimationFrame);
    for (let i = 0; i < 240; i++) {
      pad.scrollTop += 24;
      const t = await new Promise(requestAnimationFrame);
      gaps.push(t - last);
      last = t;
    }
    pad.remove();
    gaps.sort((a, b) => a - b);
    return { median_ms: +gaps[120].toFixed(2), p95_ms: +gaps[228].toFixed(2), max_ms: +gaps[239].toFixed(2) };
  });

  // Without a level the look stays as it was.
  const level = __LEVEL__;
  if (level !== null) localStorage.setItem("windowLook", JSON.stringify({ level, blur: __BLUR__ }));
  await T.invoke("proof_report", { text: JSON.stringify(out, null, 2) });
  // Shows the app with that see-through level and the sample project.
  location.reload();
})();
