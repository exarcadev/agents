import { icon_order, old_names, shades, tones } from "../exarca-kit/values.json";
import { listen } from "@tauri-apps/api/event";
import { useState, useSyncExternalStore } from "react";
import { api } from "../api";
import { forgetBackground, pickBackground, savedBackground, type Background } from "../background";
import { desktopTile } from "../exarca-kit/kit.js";

/** Appearance, saved on this Mac (not per project). Each choice is saved only
    when you pick it, so an update never writes over what an older version saved. */
const SHADES = Object.entries(shades.names) as [Shade, string][];
type Shade = keyof typeof shades.names;
type Through = "desktop" | "image";
/** The background: its shade, what shows through it, and how much (0 to 100). */
type Look = { shade: Shade; through: Through; level: number; blur: boolean };
const KEY = "windowLook";
const SHADE_KEY = "windowShade";
const THROUGH_KEY = "windowThrough";
// At 0% a picture you just picked wouldn't show.
const PICTURE_START = 30;
// How solid the page still is at 100%. The whole page fades, text too, so it
// stops before the text gets hard to read.
const MIN_OPACITY = 0.7;

// How clear the page gets at 100% with Blur off. Sharp words behind it would
// run through its own, so it keeps some of its colour.
const SHARP_LIMIT = 0.5;

export function loadLook(): Look {
  const saved = localStorage.getItem(SHADE_KEY);
  const look: Look = { shade: SHADES.find(([id]) => id === saved)?.[0] ?? "dark", through: localStorage.getItem(THROUGH_KEY) === "image" ? "image" : "desktop", level: 0, blur: true };
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "");
    if (typeof v.level === "number") look.level = Math.min(100, Math.max(0, v.level));
    if (typeof v.blur === "boolean") look.blur = v.blur;
  } catch {
    /* first run or bad value */
  }
  return look;
}

// From macOS 26 the page's own background is clear, so its surfaces go
// see-through and the text stays solid. The kit decides how far they go.
let clearPage = false;
let fullScreen = false;
let reduced = false;
let lastLook: Look | null = null;
/** The person's picture; undefined until it's read. */
let myImage: Background | null | undefined;

// The panel follows the look from here, so it's right whenever it opens.
let looks = 0;
const panels = new Set<() => void>();
const onLook = (tell: () => void) => {
  panels.add(tell);
  return () => void panels.delete(tell);
};
function changed() {
  looks++;
  panels.forEach((tell) => tell());
}

/** What shows for a saved look: without its picture that's the solid desktop look. */
const shownLook = (look: Look): Look => (look.through === "image" && !myImage ? { ...look, through: "desktop", level: 0 } : look);

function showLook() {
  if (!lastLook) return;
  const root = document.documentElement;
  const { shade, through, level, blur } = shownLook(lastLook);
  const image = through === "image";
  root.dataset.exShade = shade;
  root.classList.toggle("glass", level > 0);
  root.classList.toggle("clear-page", clearPage || image);
  root.classList.toggle("my-image", image);
  // Nothing is behind the window in macOS full screen, so the desktop look is
  // solid there. The picture is in the page, so it stays.
  const furthest = blur ? 1 : SHARP_LIMIT;
  const shown = !reduced && (image || (clearPage && !fullScreen)) ? (level / 100) * furthest : 0;
  root.style.setProperty("--ex-see-through", String(shown));
  root.classList.toggle("sharp", !blur && shown > 0);
  if (image) {
    const src = blur ? myImage!.blurred : myImage!.picture;
    const img = backdrop();
    if (img.src !== src) img.src = src;
  }
  changed();
}

/** The picture, behind the whole page (styles.css shows it with .my-image). */
function backdrop(): HTMLImageElement {
  let img = document.querySelector<HTMLImageElement>("img.backdrop");
  if (!img) {
    img = document.createElement("img");
    img.className = "backdrop";
    img.alt = "";
    document.body.prepend(img);
  }
  return img;
}

savedBackground()
  .catch((e) => {
    console.warn("background picture:", e);
    return null;
  })
  .then((saved) => {
    myImage ??= saved;
    if (lastLook) applyLook(lastLook);
  });

listen<boolean>("full-screen", (e) => {
  fullScreen = e.payload;
  showLook();
})
  .then(() => api.isFullScreen()) // The page may have loaded in full screen.
  .then((full) => {
    fullScreen = full;
    showLook();
  })
  .catch(() => {});
listen<boolean>("reduce-transparency", (e) => {
  reduced = e.payload;
  showLook();
})
  .then(() => api.reducesTransparency())
  .then((on) => {
    reduced = on;
    showLook();
  })
  .catch(() => {});

/** Before macOS 26 the app fades the whole page instead (and goes solid by itself in full screen).
    With My image the window is solid, and only the page goes see-through. */
export function applyLook(look: Look) {
  lastLook = look;
  showLook();
  const { shade, through, level, blur } = shownLook(look);
  // The shade's own colours: the bottom of the window, and whether it's light.
  const back = tones[shade][1] as string;
  const light = tones[shade][5] as boolean;
  api.setWindowLook(through === "image" ? 1 : 1 - (level / 100) * (1 - MIN_OPACITY), blur, back, light).then((clear) => {
    clearPage = clear;
    showLook();
  }).catch((e) => console.warn("window look:", e));
}

/** Chat text size, saved on this Mac. Sets --chat-font for agent chats. */
export const TEXT_SIZES = [
  { id: "small", label: "Small", px: 13.5 },
  { id: "medium", label: "Medium", px: 15 },
  { id: "large", label: "Large", px: 16.5 },
] as const;
type TextSize = (typeof TEXT_SIZES)[number]["id"];
const TEXT_KEY = "chatTextSize";

export function loadTextSize(): TextSize {
  const v = localStorage.getItem(TEXT_KEY);
  return TEXT_SIZES.some((t) => t.id === v) ? (v as TextSize) : "medium";
}

export function applyTextSize(size: TextSize) {
  const px = TEXT_SIZES.find((t) => t.id === size)?.px ?? 15;
  document.documentElement.style.setProperty("--chat-font", `${px}px`);
}

/** The colours on offer, from exarca-kit: ids like "sea-green". */
const COLOURS = icon_order.map((id) => ({ id, label: (id[0].toUpperCase() + id.slice(1)).replace("-", " ") }));

function loadColour(): string {
  // Before the look followed the icon, some people set only an accent colour.
  const v = localStorage.getItem(ICON_KEY) ?? localStorage.getItem("accentColour") ?? "";
  // Older versions saved other names for some colours.
  const id = (old_names as Record<string, string>)[v] ?? v;
  return icon_order.includes(id) ? id : "cyan";
}

/** The app icon, saved on this Mac: shown in the Dock while the app is open. The whole look follows it (kit.css). */
// `finish` is only for a test in look.rs, which finds these lines by it.
const FINISHES = [
  { id: "glass", label: "Glass", finish: true },
  { id: "plastic", label: "Plastic", finish: true },
  { id: "classic", label: "Dots", finish: true },
] as const;
type Finish = (typeof FINISHES)[number]["id"];
type AppIcon = { finish: Finish; colour: string };
const ICON_KEY = "appIconColour";
const FINISH_KEY = "appIconFinish";
const PICTURES = import.meta.glob<string>("../assets/icons/*.png", { eager: true, import: "default" });
const picture = (finish: Finish, colour: string) => PICTURES[`../assets/icons/${finish}-${colour}.png`];

const iconName = (finish: Finish, colour: string) => `${COLOURS.find((c) => c.id === colour)?.label}, ${FINISHES.find((f) => f.id === finish)?.label}`;

export function loadIcon(): AppIcon {
  const v = localStorage.getItem(FINISH_KEY);
  return { finish: FINISHES.find((f) => f.id === v)?.id ?? "glass", colour: loadColour() };
}

export function applyIcon({ finish, colour }: AppIcon) {
  document.documentElement.dataset.exColour = colour;
  document.documentElement.dataset.exStyle = finish;
  api.setAppIcon(`${finish}-${colour}`).catch((e) => console.warn("app icon:", e));
}

// These belong together: see shownLook for a picture that's gone.
function pickGlass(next: Look) {
  applyLook(next);
  localStorage.setItem(THROUGH_KEY, next.through);
  localStorage.setItem(KEY, JSON.stringify({ level: next.level, blur: next.blur }));
}

let picking = false;
let pictureError: string | null = null;

/** Goes on if Settings closes meanwhile: a large picture takes a moment. */
async function pickImage() {
  if (picking) return;
  picking = true;
  pictureError = null;
  changed();
  try {
    if (!myImage || lastLook?.through === "image") {
      const next = await pickBackground();
      if (!next) return;
      const old = myImage ?? null;
      myImage = next;
      showLook();
      forgetBackground(old);
    }
    const now = shownLook(lastLook ?? loadLook());
    pickGlass({ ...now, through: "image", level: now.level || PICTURE_START });
  } catch (e) {
    pictureError = e instanceof Error ? e.message : String(e);
  } finally {
    picking = false;
    changed();
  }
}

const DESKTOP_TILE = { __html: desktopTile + "<span>Desktop</span>" };

export function Appearance() {
  useSyncExternalStore(onLook, () => looks);
  const saved = lastLook ?? loadLook();
  const look = shownLook(saved);
  const [textSize, setTextSize] = useState<TextSize>(loadTextSize);
  const [icon, setIcon] = useState<AppIcon>(loadIcon);
  const pickIcon = (next: AppIcon) => {
    setIcon(next);
    applyIcon(next);
    localStorage.setItem(ICON_KEY, next.colour);
    localStorage.setItem(FINISH_KEY, next.finish);
  };
  const pickShade = (shade: Shade) => {
    applyLook({ ...saved, shade });
    localStorage.setItem(SHADE_KEY, shade);
  };
  const pickTextSize = (size: TextSize) => {
    setTextSize(size);
    applyTextSize(size);
    localStorage.setItem(TEXT_KEY, size);
  };
  return (
    <div className="ex-appearance">
      <h3>
        App icon <span>{iconName(icon.finish, icon.colour)}</span>
      </h3>
      <div className="ex-icons" role="group" aria-label="App icon">
        {FINISHES.map((f) =>
          COLOURS.map((c) => (
            <button key={f.id + c.id} aria-pressed={icon.finish === f.id && icon.colour === c.id} aria-label={iconName(f.id, c.id)} title={iconName(f.id, c.id)} onClick={() => pickIcon({ finish: f.id, colour: c.id })}>
              <img src={picture(f.id, c.id)} alt="" />
            </button>
          )),
        )}
      </div>
      <p className="hint">Your icon shows in the Dock. Elsewhere, such as in Finder, the app keeps the cyan glass one.</p>
      <h3>Background</h3>
      <div className="ex-shades" role="group" aria-label="Background">
        {SHADES.map(([id, label]) => (
          <button key={id} className={`ex-shade-${id}`} aria-pressed={look.shade === id} onClick={() => pickShade(id)}>
            {label}
          </button>
        ))}
      </div>
      <div className="ex-sub">
        <span id="through-label">Shows through</span>
      </div>
      <div className="ex-through" role="group" aria-labelledby="through-label">
        <button className="ex-desktop" aria-pressed={look.through === "desktop"} onClick={() => pickGlass({ ...look, through: "desktop" })} dangerouslySetInnerHTML={DESKTOP_TILE} />
        <button
          className={"ex-image" + (myImage ? "" : " ex-empty")}
          style={myImage ? ({ "--ex-picture": `url(${myImage.picture})` } as React.CSSProperties) : undefined}
          aria-pressed={look.through === "image"}
          title={myImage && look.through === "image" ? "Choose another picture" : undefined}
          disabled={picking}
          onClick={pickImage}
        >
          My image
        </button>
      </div>
      {pictureError && (
        <p className="hint" role="alert">
          {pictureError}
        </p>
      )}
      <div className="ex-sub">
        <span>Transparency</span>
        <span>{look.level}%</span>
      </div>
      <input
        type="range"
        className="ex-slider"
        style={{ "--ex-at": `${look.level}%` } as React.CSSProperties}
        min={0}
        max={100}
        step={1}
        value={look.level}
        aria-label="Transparency"
        title="Slide right to see more of the desktop or your picture. The desktop doesn't show in macOS full screen, and nothing shows with Reduce Transparency on in macOS Settings."
        onChange={(e) => pickGlass({ ...look, level: Number(e.target.value) })}
      />
      <div className="ex-ends">
        <span>Solid</span>
        <span>Clear</span>
      </div>
      <div className="ex-switch-row" hidden={look.level === 0}>
        <span id="blur-label">Blur</span>
        <button className="ex-switch" role="switch" aria-checked={look.blur} aria-labelledby="blur-label" title="Blurs what shows through" onClick={() => pickGlass({ ...look, blur: !look.blur })} />
      </div>
      <h3>Chat text</h3>
      <div className="text-size-seg" role="group" aria-label="Chat text size">
        {TEXT_SIZES.map((t) => (
          <button key={t.id} aria-pressed={textSize === t.id} className={textSize === t.id ? "on" : ""} onClick={() => pickTextSize(t.id)}>
            {t.label}
          </button>
        ))}
      </div>
    </div>
  );
}
