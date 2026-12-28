// Run by proof.rs with EXARCA_PROOF_SLIDER=1: drags the Transparency slider in
// Settings with real mouse events, lets go in different places, and notes
// whether Settings stays open. Puts the look back as it was.
(async () => {
  const T = window.__TAURI_INTERNALS__;
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const mouse = (kind, [x, y]) => T.invoke("proof_mouse", { kind, x, y }).then(() => wait(30));
  const name = (e) => (e.target.className && String(e.target.className)) || e.target.tagName || "page";
  const slider = () => document.querySelector(".modal .ex-slider");
  const saved = localStorage.getItem("windowLook");
  const out = { in_view: !document.hidden, drags: {} };
  let seen = [];
  for (const kind of ["mousedown", "mouseup", "click"]) addEventListener(kind, (e) => seen.push(`${kind}: ${name(e)}`), true);

  const open = async () => {
    if (!slider()) document.querySelector('button[aria-label="Settings"]').click();
    await wait(400);
    slider().scrollIntoView({ block: "center" });
    await wait(100);
  };
  const drag = async (label, to) => {
    await open();
    const s = slider().getBoundingClientRect();
    const y = s.top + s.height / 2;
    const from = [s.left + 9 + ((s.width - 18) * slider().value) / 100, y];
    const end = to(s, y, document.querySelector(".modal").getBoundingClientRect());
    const before = slider().value;
    seen = [];
    await mouse("down", from);
    for (let i = 1; i <= 12; i++) await mouse("drag", [from[0] + ((end[0] - from[0]) * i) / 12, from[1] + ((end[1] - from[1]) * i) / 12]);
    const at = slider() && slider().value;
    await mouse("up", end);
    await wait(700);
    out.drags[label] = { from: before, to: at, still_open: !!slider(), seen: [...seen] };
  };
  try {
    await drag("let go on the slider, middle", (s, y) => [s.left + s.width / 2, y]);
    await drag("let go on the slider, right end", (s, y) => [s.right - 5, y]);
    await drag("let go on the slider, left end", (s, y) => [s.left + 5, y]);
    await drag("let go right of Settings", (s, y, m) => [m.right + 60, y]);
    await drag("let go left of Settings", (s, y, m) => [m.left - 60, y]);
    await drag("let go right of Settings, lower down", (s, y, m) => [m.right + 60, y + 60]);
    // Pressing and letting go beside it must still close it.
    await open();
    const m = document.querySelector(".modal").getBoundingClientRect();
    await mouse("down", [m.right + 60, m.top + 200]);
    await mouse("up", [m.right + 60, m.top + 200]);
    await wait(500);
    out.click_beside_closes = !slider();
  } catch (e) {
    out.failed = String((e && e.message) || e);
  }
  if (saved === null) localStorage.removeItem("windowLook");
  else localStorage.setItem("windowLook", saved);
  await T.invoke("proof_report", { text: JSON.stringify(out, null, 2) });
  location.reload();
})();
