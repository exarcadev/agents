import { api } from "./api";

/** My image (Appearance): the person's picture behind the page, and a blurred
 *  copy made once, so moving the slider stays smooth. Both are blob addresses. */
export type Background = { picture: string; blurred: string };

const LONGEST = 2560;
// The copy is small, and stretched over the window it comes out soft: about
// 30 px of blur in a window of 1400 by 875.
const BLURRED_WIDTH = 320;
const BLURRED_HEIGHT = 200;
const BLUR = 6;

const fromBase64 = (b64: string) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
const address = (b64: string, type = "") => URL.createObjectURL(new Blob([fromBase64(b64)], { type }));

function draw(img: HTMLImageElement, scale: number): CanvasRenderingContext2D {
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(img.naturalWidth * scale));
  canvas.height = Math.max(1, Math.round(img.naturalHeight * scale));
  const ctx = canvas.getContext("2d")!;
  // Behind the see-through parts of a picture.
  ctx.fillStyle = "#1d1d1f";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
  return ctx;
}

/** Averages each pixel with its neighbours along one direction. */
function smear(from: Uint8ClampedArray, to: Uint8ClampedArray, lines: number, length: number, line: number, step: number) {
  const size = BLUR * 2 + 1;
  const at = (l: number, i: number) => (l * line + Math.min(length - 1, Math.max(0, i)) * step) * 4;
  for (let l = 0; l < lines; l++)
    for (let c = 0; c < 3; c++) {
      let sum = 0;
      for (let i = -BLUR; i <= BLUR; i++) sum += from[at(l, i) + c];
      for (let i = 0; i < length; i++) {
        to[at(l, i) + c] = sum / size;
        sum += from[at(l, i + BLUR + 1) + c] - from[at(l, i - BLUR) + c];
      }
    }
}

/** WebKit has no blur for canvases. Three plain averages look like one. */
function blur(ctx: CanvasRenderingContext2D) {
  const { width: w, height: h } = ctx.canvas;
  const image = ctx.getImageData(0, 0, w, h);
  const other = new Uint8ClampedArray(image.data);
  for (let i = 0; i < 3; i++) {
    smear(image.data, other, h, w, w, 1);
    smear(other, image.data, w, h, 1, w);
  }
  ctx.putImageData(image, 0, 0);
}

const jpeg = (ctx: CanvasRenderingContext2D) => ctx.canvas.toDataURL("image/jpeg", 0.9).split(",")[1];

/** Asks for a picture, keeps it for next time and returns it; null when cancelled. */
export async function pickBackground(): Promise<Background | null> {
  const file = await api.pickBackground();
  if (!file) return null;
  const img = new Image();
  const src = address(file);
  try {
    img.src = src;
    await img.decode().catch(() => {
      throw new Error("Couldn't open that picture. Try a JPEG or PNG.");
    });
    const picture = jpeg(draw(img, Math.min(1, LONGEST / Math.max(img.naturalWidth, img.naturalHeight))));
    const small = draw(img, Math.min(1, Math.max(BLURRED_WIDTH / img.naturalWidth, BLURRED_HEIGHT / img.naturalHeight)));
    blur(small);
    const blurred = jpeg(small);
    await api.saveBackground(picture, blurred);
    return { picture: address(picture, "image/jpeg"), blurred: address(blurred, "image/jpeg") };
  } finally {
    URL.revokeObjectURL(src);
  }
}

/** The picture kept from last time, or null. */
export async function savedBackground(): Promise<Background | null> {
  const saved = await api.background();
  return saved && { picture: address(saved[0], "image/jpeg"), blurred: address(saved[1], "image/jpeg") };
}

export function forgetBackground(b: Background | null) {
  if (b) Object.values(b).forEach((url) => URL.revokeObjectURL(url));
}
