// Draws the app icon in every finish and colour and writes all the icon files. From the
// repository root: node src-tauri/icons/source/make-icons.js (needs
// Playwright's Chromium, which handles the SVG blurs and masks).
//
// The glass icon, the app's own: a coloured ball behind three frosted-glass discs, on a graphite
// tile. The tile follows Apple's macOS grid (824 px body, 185.4 px corners,
// centred on 1024 px). macOS 26 shows any other outline shrunk onto a grey
// plate, so keep it. The tile also has to be fully opaque: a few slightly
// see-through pixels inside it can bring the plate too (checked below).
//
// The plastic and classic icons are drawings of their own, in plastic/ and
// classic/: one file per colour and size range.
const { chromium } = require('playwright');
const fs = require('fs');
const path = require('path');

// Highlight, main and shade of the ball. Same ids and values as the
// look, ui/src/exarca-kit/values.json. Cyan is the app's own icon.
const COLOURS = {
  cyan: ['#d2fbff', '#62dcf0', '#1f9dba'],
  'ice-blue': ['#d9ecff', '#8cc0f8', '#4a86dc'],
  blue: ['#bccdff', '#4f78f0', '#2745b8'],
  navy: ['#8ea6e4', '#25459a', '#0f2257'],
  midnight: ['#5a75cf', '#0e1f5a', '#030819'],
  purple: ['#e4deff', '#ab9bf6', '#6f58d8'],
  'sea-green': ['#cdf6e8', '#6fd3b7', '#2c9c82'],
  green: ['#a9f2c6', '#3cc47c', '#16814a'],
  lime: ['#f0fcb4', '#c0e84c', '#7fa51c'],
  yellow: ['#ffe0a0', '#f3bd5c', '#d98f2e'],
  orange: ['#ffdcb0', '#ff9a3a', '#d4600c'],
  coral: ['#ffd6c4', '#ff8a65', '#d9502c'],
  red: ['#ffc2b8', '#ee4b43', '#a01a1e'],
  white: ['#ffffff', '#dcdde1', '#a3a5ad'],
};
// ball and discs: [cx, cy, r]; glass: how white each disc is, top and bottom.
const NORMAL = {
  ball: [640, 460, 160],
  discs: [[860, 900, 330], [180, 860, 350], [520, 1010, 390]],
  glass: [[0.45, 0.24], [0.63, 0.336], [0.855, 0.456]],
};
// A bolder drawing for 64 px and under, and for the small ones in the UI.
const SMALL = {
  ball: [640, 420, 200],
  discs: [[880, 900, 340], [170, 850, 340], [520, 1030, 390]],
  glass: [[0.405, 0.216], [0.495, 0.264], [0.9, 0.48]],
};

const AREA = 'x="-600" y="-200" width="1900" height="1424"';
const circle = ([cx, cy, r]) => `<circle cx="${cx}" cy="${cy}" r="${r}"/>`;
const blur = (id, d) => `<filter id="${id}" filterUnits="userSpaceOnUse" ${AREA}><feGaussianBlur stdDeviation="${d}"/></filter>`;

function svg([light, main, shade], { ball, discs, glass }, viewBox = '0 0 1024 1024') {
  const [cx, cy, r] = ball;
  // Each disc blurs what's under it, adds white, a shadow and a bright top edge.
  // The disc edges are drawn as two masks that meet, which leaves them a little
  // see-through, so the plain tile goes under everything.
  let defs = '';
  let scene = `<rect x="-300" y="-300" width="1624" height="1624" fill="url(#tile)"/><circle cx="${cx}" cy="${cy}" r="${r + 6}" fill="${main}" opacity=".4" filter="url(#glow)"/><circle cx="${cx}" cy="${cy}" r="${r}" fill="url(#ball)"/>`;
  discs.forEach((disc, i) => {
    const c = circle(disc);
    defs += `<g id="under${i}">${scene}</g>
<linearGradient id="glass${i}" gradientUnits="userSpaceOnUse" x1="0" y1="250" x2="0" y2="800"><stop offset="0" stop-color="#fff" stop-opacity="${glass[i][0]}"/><stop offset="1" stop-color="#fff" stop-opacity="${glass[i][1]}"/></linearGradient>
<mask id="in${i}" maskUnits="userSpaceOnUse" ${AREA}><g fill="#fff">${c}</g></mask>
<mask id="out${i}" maskUnits="userSpaceOnUse" ${AREA}><rect ${AREA} fill="#fff"/><g fill="#000">${c}</g></mask>
<mask id="edge${i}" maskUnits="userSpaceOnUse" ${AREA}><g fill="#fff">${c}</g><g transform="translate(0 5)" fill="#000">${c}</g></mask>
`;
    scene = `<g mask="url(#out${i})"><use href="#under${i}"/><g transform="translate(0 18)" fill="#000" opacity=".34" filter="url(#shadow)">${c}</g></g><g mask="url(#in${i})"><use href="#under${i}" filter="url(#frost)"/><rect ${AREA} fill="url(#glass${i})"/></g><rect ${AREA} fill="#fff" opacity=".8" mask="url(#edge${i})"/>`;
  });
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${viewBox}"><defs>
<radialGradient id="ball" cx=".36" cy=".28" r=".85"><stop offset="0" stop-color="${light}"/><stop offset=".42" stop-color="${main}"/><stop offset="1" stop-color="${shade}"/></radialGradient>
<linearGradient id="tile" gradientUnits="userSpaceOnUse" x1="100" y1="100" x2="306" y2="924"><stop offset="0" stop-color="#545558"/><stop offset="1" stop-color="#19191b"/></linearGradient>
<linearGradient id="rim" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".5"/><stop offset=".35" stop-color="#fff" stop-opacity=".06"/><stop offset="1" stop-color="#fff" stop-opacity=".12"/></linearGradient>
<clipPath id="body"><rect x="100" y="100" width="824" height="824" rx="185.4"/></clipPath>
${blur('frost', 24)}${blur('shadow', 20)}${blur('glow', 30)}
${defs}</defs>
<rect x="100" y="100" width="824" height="824" rx="185.4" fill="url(#tile)"/>
<g clip-path="url(#body)">${scene}</g>
<rect x="103" y="103" width="818" height="818" rx="182.4" fill="none" stroke="url(#rim)" stroke-width="6"/>
</svg>
`;
}

const TILE = '100 100 824 824';
const drawing = (finish, id, range) => fs.readFileSync(path.join(__dirname, finish, `${id}${range}.svg`), 'utf8');
// Which drawing each finish uses at a size. The last argument crops to the tile.
const FINISHES = {
  glass: (id, size, box) => svg(COLOURS[id], size <= 64 ? SMALL : NORMAL, box),
  plastic: (id, size) => drawing('plastic', id, size <= 64 ? '-small' : ''),
  classic: (id, size) => drawing('classic', id, size <= 48 ? '-tiny' : size <= 64 ? '-small' : size <= 256 ? '-medium' : ''),
};
function draw(finish, id, size, box = '0 0 1024 1024') {
  return FINISHES[finish](id, size, box).replace(/viewBox="[^"]*"/, `viewBox="${box}"`);
}

// .icns: a list of [type, bytes]. 16 and 32 px at 1x use the old RGB + mask
// format, which every macOS reads; the rest are PNGs.
function icns(entries) {
  const parts = entries.map(([type, data]) => {
    const head = Buffer.alloc(8);
    head.write(type, 'latin1');
    head.writeUInt32BE(data.length + 8, 4);
    return Buffer.concat([head, data]);
  });
  const head = Buffer.alloc(8);
  head.write('icns', 'latin1');
  head.writeUInt32BE(parts.reduce((n, p) => n + p.length, 8), 4);
  return Buffer.concat([head, ...parts]);
}
const channel = (rgba, c) => Buffer.from(rgba.filter((_, i) => i % 4 === c));
// Run-length encoding, written as plain runs of up to 128 bytes.
function runs(bytes) {
  const out = [];
  for (let i = 0; i < bytes.length; i += 128) {
    const run = bytes.subarray(i, i + 128);
    out.push(Buffer.from([run.length - 1]), run);
  }
  return Buffer.concat(out);
}

// .ico holding PNGs.
function ico(images) {
  const head = Buffer.alloc(6 + 16 * images.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(images.length, 4);
  let at = head.length;
  images.forEach(([size, png], i) => {
    const o = 6 + 16 * i;
    head[o] = head[o + 1] = size % 256; // 0 means 256
    head.writeUInt16LE(1, o + 4);
    head.writeUInt16LE(32, o + 6);
    head.writeUInt32LE(png.length, o + 8);
    head.writeUInt32LE(at, o + 12);
    at += png.length;
  });
  return Buffer.concat([head, ...images.map(([, png]) => png)]);
}

(async () => {
  const icons = path.join(__dirname, '..');
  const ui = path.join(icons, '../../ui/src/assets/icons');
  fs.mkdirSync(path.join(icons, 'colours'), { recursive: true });
  fs.mkdirSync(ui, { recursive: true });
  const browser = await chromium.launch();
  const page = await browser.newPage();
  const png = async (source, size) => {
    await page.setViewportSize({ width: size, height: size });
    await page.setContent(`<body style="margin:0;background:transparent"><style>svg{display:block;width:${size}px;height:${size}px}</style>${source}</body>`);
    return page.screenshot({ omitBackground: true });
  };
  // Every pixel well inside the tile has to be opaque.
  const checkOpaque = (px, size, name) => {
    const k = size / 1024;
    const [from, to, r] = [100 * k + 2, 924 * k - 2, 185.4 * k];
    for (let y = Math.ceil(from); y < to - 1; y++) {
      for (let x = Math.ceil(from); x < to - 1; x++) {
        const dx = Math.max(from + r - x, x + 1 - (to - r), 0);
        const dy = Math.max(from + r - y, y + 1 - (to - r), 0);
        if (Math.hypot(dx, dy) < r && px[(y * size + x) * 4 + 3] !== 255) throw new Error(`${name} at ${size} px is see-through at ${x},${y}`);
      }
    }
  };
  // RGBA bytes, passed back as base64 because a plain list is slow at 1024 px.
  const pixels = async (image) => {
    const data = await page.evaluate(async (url) => {
      const img = new Image();
      img.src = url;
      await img.decode();
      const c = document.createElement('canvas');
      c.width = img.width;
      c.height = img.height;
      const g = c.getContext('2d');
      g.drawImage(img, 0, 0);
      const rgba = g.getImageData(0, 0, c.width, c.height).data;
      return new Promise((done) => {
        const reader = new FileReader();
        reader.onload = () => done(reader.result.split(',')[1]);
        reader.readAsDataURL(new Blob([rgba]));
      });
    }, `data:image/png;base64,${image.toString('base64')}`);
    return Buffer.from(data, 'base64');
  };

  for (const finish in FINISHES) for (const id in COLOURS) {
    const colour = COLOURS[id];
    const main = finish === 'glass' && id === 'cyan';
    const at = {};
    // The others only show in the Dock and the app switcher, 256 px at most.
    for (const size of main ? [16, 32, 48, 64, 128, 256, 512, 1024] : [16, 32, 64, 128, 256]) at[size] = await png(draw(finish, id, size), size);
    for (const size in at) checkOpaque(await pixels(at[size]), Number(size), `${finish} ${id}`);
    const entries = [];
    for (const [size, rgb, mask] of [[16, 'is32', 's8mk'], [32, 'il32', 'l8mk']]) {
      const px = await pixels(at[size]);
      entries.push([rgb, Buffer.concat([0, 1, 2].map((c) => runs(channel(px, c))))], [mask, channel(px, 3)]);
    }
    entries.push(['ic11', at[32]], ['ic12', at[64]], ['ic07', at[128]], ['ic13', at[256]]);
    if (main) {
      entries.push(['ic08', at[256]], ['ic14', at[512]], ['ic09', at[512]], ['ic10', at[1024]]);
      fs.writeFileSync(path.join(icons, 'icon.icns'), icns(entries));
      fs.writeFileSync(path.join(icons, 'icon.ico'), ico([16, 32, 48, 64, 256].map((s) => [s, at[s]])));
      for (const [name, size] of [['32x32', 32], ['128x128', 128], ['128x128@2x', 256], ['icon', 512]]) fs.writeFileSync(path.join(icons, `${name}.png`), at[size]);
      fs.writeFileSync(path.join(__dirname, 'icon.svg'), svg(colour, NORMAL));
      fs.writeFileSync(path.join(__dirname, 'icon-small.svg'), svg(colour, SMALL));
      fs.writeFileSync(path.join(__dirname, 'icon-1024.png'), at[1024]);
    } else {
      fs.writeFileSync(path.join(icons, 'colours', `${finish}-${id}.icns`), icns(entries));
    }
    // For the Appearance panel: cropped to the tile.
    fs.writeFileSync(path.join(ui, `${finish}-${id}.png`), await png(draw(finish, id, 64, TILE), 72));
  }
  await browser.close();
})();
