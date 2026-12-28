# App icon source

A coloured ball behind three frosted-glass discs on a graphite rounded square
(Apple's macOS grid: 824 px body, 185.4 px corners, 1024 px canvas). Keep that
outline: macOS 26 shows any other shape, a superellipse included, shrunk onto
a grey plate. The same happens when pixels inside the tile are see-through, so
the script stops if it finds any. 64 px and under, and the small ones in the
UI, use a bolder drawing.

`make-icons.js` holds the drawing of the glass icon and the fourteen
colours, and writes every icon file. The plastic icons are SVGs in
`plastic/`, and those called Dots in the app in `classic/`. To change an icon, edit it there, then from the repository root:

```sh
npm i --no-save playwright && npx playwright install chromium   # once
node src-tauri/icons/source/make-icons.js
```

- `src-tauri/icons/`: the app's own icon, cyan.
- `src-tauri/icons/colours/`: the other finishes and colours, for
  Appearance > App icon, 256 px at most
  (`src-tauri/src/look.rs` shows them).
- `ui/src/assets/icons/`: small ones for the Appearance panel.
- `icon.svg`, `icon-small.svg` and `icon-1024.png` here: the cyan icon to look
  at or reuse. Written by the script, so don't edit them.
