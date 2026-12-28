# Exarca look

Version **1.9.0**: the colours, fonts, app mark, keyboard shortcuts list and glass values that Exarca Agents is drawn with. The files are generated, so don't edit them by hand.

| File | For |
|---|---|
| `values.json` | Every number and colour. The other files are made from it. |
| `kit.css` | The look, as classes. |
| `kit.js` | The app's mark, the picture on the Desktop button, and the Keyboard Shortcuts list. |
| `fonts/` | The fonts, digits already equal in width, with both licences. The licences ship with the app. |
| `SHA256SUMS` | Shows whether a file was changed. `scripts/check.sh` checks it. |

When the kit is updated, keep only what this app uses: its own mark in `kit.js`, no `kit.rs` and no reference pictures, and this README. Then write `SHA256SUMS` again.
