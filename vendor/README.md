# Changed copies of three crates

Apple's developer agreement (section 3.3.1 A) doesn't allow private features. Tauri's window and web view crates use a few on macOS, so the app builds from these copies instead (`[patch.crates-io]` in `Cargo.toml`). Everything else in them is as published on crates.io, minus examples and other files the build doesn't need.

| Crate | What was taken out on macOS |
| --- | --- |
| `wry` 0.58.2 | The private WebKit settings `drawsBackground` (see-through page), `allowsPictureInPictureMediaPlayback`, `fullScreenEnabled` (macOS before 12.3) and `developerExtrasEnabled` (debug builds) |
| `tao` 0.38.0 | Undocumented mouse pointers (the nearest public ones are used) and the private `_wantsKeyDownForEvent:`, which caught Control+Tab |
| `window-vibrancy` 0.8.1 | The private `setCornerRadius:` on `NSVisualEffectView`; its layer is used |

`wry` still calls the private `_inspector` in debug builds (the web inspector). Release builds don't have it.

`scripts/check-private.sh` looks for private features in a finished app.

To update one: copy the new version here, take the same parts out, and run that script on a new build. Cargo ignores a copy whose version no longer fits what Tauri asks for, and only warns.

## Added to `wry`: the page in Apple's own SwiftUI web view

From macOS 26, `wry` can show the page in SwiftUI's `WebView` (`src/wkwebview/clear/`), because only that one lets an app hide the page's background with public features. A see-through window then keeps solid text. `Clear.swift` holds the Apple side and `clear/mod.rs` the link to it; `build.rs` compiles the Swift file, which needs the macOS 26 SDK. The app turns it on in `src-tauri/src/look.rs` (`choose_page`).

Tauri itself is unchanged: its start scripts, message handler and custom protocols (which check each call's key and origin) are the same ones the older page uses. Not there in this page: file inputs (`<input type="file">`), downloads, page titles, the result of a script, going back and forward, zoom, printing, a background colour, new windows, the web's own alert boxes and opening the web inspector from the app. The app uses none of them.

## Added to `tao`: a question before quitting

macOS asks an app's delegate whether it may quit (`applicationShouldTerminate:`), and `tao` doesn't answer. `platform::macos::MAY_QUIT` holds the app's answer, so it can ask you first while agents work (`src-tauri/src/quit.rs`).
