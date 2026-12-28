//! Transparent mode, full screen and the app icon.
//!
//! See-through is done with public Apple features only, because Apple's
//! developer agreement doesn't allow private ones. The window is made
//! non-opaque, with frosted glass over the desktop when blur is on. From
//! macOS 26 the page sits in Apple's own SwiftUI web view with its background
//! hidden, so the page's surfaces go see-through and its text stays solid
//! (see choose_page). Before that the whole page is faded, text included.
//!
//! macOS full screen moves the window to a Space of its own with nothing
//! behind it, so a see-through window would show only black there. The
//! window goes solid while in full screen and back to see-through after. It's
//! also solid while Reduce Transparency is on in macOS's own settings.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use tauri::{Emitter, Manager, Runtime, WebviewWindow};

/// The page never gets fainter than this, so its text can't disappear.
const MIN_OPACITY: f64 = 0.3;

/// The background of the Dark shade, also in index.html.
const BACK: u32 = 0x1d1d1f;

pub struct LookState {
    /// What the Appearance settings ask for: how solid the page is, 1 for
    /// not see-through (an f64 as bits).
    opacity: AtomicU64,
    /// Blur what's behind the window.
    blur: AtomicBool,
    /// The page's own background (0xRRGGBB): seen while it loads or resizes.
    back: AtomicU32,
    /// The page is a light one. The frosted glass and window buttons follow.
    light: AtomicBool,
    /// The window is in full screen (so it's solid whatever the settings say).
    full_screen: AtomicBool,
    /// Reduce Transparency is on in macOS's settings (solid as well).
    reduced: AtomicBool,
    /// The frosted glass is there now.
    blurred: AtomicBool,
    /// The page has loaded. Until then it's hidden: it would flash white.
    loaded: AtomicBool,
}

impl Default for LookState {
    fn default() -> Self {
        Self { opacity: AtomicU64::new(1f64.to_bits()), blur: AtomicBool::new(true), back: AtomicU32::new(BACK), light: AtomicBool::new(false), full_screen: AtomicBool::new(false), reduced: AtomicBool::new(false), blurred: AtomicBool::new(false), loaded: AtomicBool::new(false) }
    }
}

type CmdResult<T> = Result<T, String>;

static CLEAR_PAGE: AtomicBool = AtomicBool::new(false);

/// Picks how the page is shown: in Apple's SwiftUI web view from macOS 26 on,
/// where its background can be hidden. Call this first in main, before
/// anything else runs: it sets the variable vendor/wry reads.
/// EXARCA_PAGE_FADE=1 keeps the older way, to compare them.
pub fn choose_page() {
    #[cfg(target_os = "macos")]
    if objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersion().majorVersion >= 26 && std::env::var_os("EXARCA_PAGE_FADE").is_none() {
        std::env::set_var("WRY_CLEAR_PAGE", "1");
        CLEAR_PAGE.store(true, Relaxed);
        return;
    }
    std::env::remove_var("WRY_CLEAR_PAGE");
}

/// What the settings come to: how solid the page is, and whether the window is
/// see-through.
fn wanted(opacity: f64, solid: bool, loaded: bool) -> (f64, bool) {
    let see_through = opacity < 1.0 && !solid;
    let page = match (loaded, see_through) {
        (false, _) => 0.0,
        (true, true) => opacity,
        (true, false) => 1.0,
    };
    (page, see_through)
}

fn apply<R: Runtime>(window: &WebviewWindow<R>, look: &LookState) -> tauri::Result<()> {
    use tauri::utils::config::WindowEffectsConfig;
    use tauri::window::{Effect, EffectState};
    let solid = look.full_screen.load(Relaxed) || look.reduced.load(Relaxed);
    let (page, see_through) = wanted(f64::from_bits(look.opacity.load(Relaxed)), solid, look.loaded.load(Relaxed));
    // Setting it again would take the glass away and put new glass in: a
    // flash on every step of the transparency slider.
    let blur = see_through && look.blur.load(Relaxed);
    if look.blurred.load(Relaxed) != blur {
        let effects = blur.then(|| WindowEffectsConfig {
            effects: vec![Effect::UnderWindowBackground],
            state: Some(EffectState::Active),
            ..Default::default()
        });
        window.set_effects(effects)?;
        look.blurred.store(blur, Relaxed);
    }
    // A page with a clear background isn't faded: it does that itself.
    let page = if page > 0.0 && CLEAR_PAGE.load(Relaxed) { 1.0 } else { page };
    fade_page(window, page, see_through, look.back.load(Relaxed))
}

/// How much of the page's own colour a see-through window keeps. On a fully
/// clear window macOS casts the window's shadow from every word and line in
/// it, and lets clicks fall through to what's behind.
#[cfg(target_os = "macos")]
fn window_tint() -> f64 {
    #[cfg(feature = "proof")]
    if let Some(tint) = std::env::var("EXARCA_PROOF_TINT").ok().and_then(|t| t.parse().ok()) {
        return tint;
    }
    if CLEAR_PAGE.load(Relaxed) { 0.02 } else { 0.0 }
}

#[cfg(target_os = "macos")]
fn fade_page<R: Runtime>(window: &WebviewWindow<R>, page: f64, see_through: bool, back: u32) -> tauri::Result<()> {
    use objc2_app_kit::{NSColor, NSView, NSWindow};
    window.with_webview(move |w| {
        // SAFETY: tauri runs this on the main thread, with pointers to the
        // web view (an NSView) and its window that are valid while it runs.
        let (view, win) = unsafe { (&*w.inner().cast::<NSView>(), &*w.ns_window().cast::<NSWindow>()) };
        view.setAlphaValue(page);
        win.setOpaque(!see_through);
        let [_, r, g, b] = back.to_be_bytes().map(|c| f64::from(c) / 255.0);
        let back = NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, if see_through { window_tint() } else { 1.0 });
        win.setBackgroundColor(Some(&back));
        #[cfg(feature = "proof")]
        win.setHasShadow(std::env::var_os("EXARCA_PROOF_NO_SHADOW").is_none());
        // macOS draws the window's shadow from what the window shows.
        win.invalidateShadow();
    })
}

/// See-through mode is macOS only.
#[cfg(not(target_os = "macos"))]
fn fade_page<R: Runtime>(_window: &WebviewWindow<R>, _page: f64, _see_through: bool, _back: u32) -> tauri::Result<()> {
    Ok(())
}

/// macOS Settings > Accessibility > Display > Reduce Transparency.
#[cfg(target_os = "macos")]
fn reduce_transparency() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

#[cfg(not(target_os = "macos"))]
fn reduce_transparency() -> bool {
    false
}

/// Call this as the app starts, before the page has loaded.
pub fn before_load<R: Runtime>(window: &WebviewWindow<R>) {
    let look = window.state::<LookState>();
    look.reduced.store(reduce_transparency(), Relaxed);
    if let Err(e) = apply(window, &look) {
        tracing::warn!("window look: {e}");
    }
}

/// Call this once the page has loaded: shows it.
pub fn page_loaded<R: Runtime>(window: &WebviewWindow<R>) {
    let look = window.state::<LookState>();
    look.loaded.store(true, Relaxed);
    if let Err(e) = apply(window, &look) {
        tracing::warn!("window look: {e}");
    }
}

/// `opacity` is how solid the page is: 1 turns see-through off. `back` is the
/// page's background ("#1d1d1f") and `light` says whether that's a light one.
/// Returns whether the page's background is clear, so the page itself has to
/// go see-through instead of being faded.
#[tauri::command]
pub fn set_window_look(window: tauri::WebviewWindow, look: tauri::State<LookState>, opacity: f64, blur: bool, back: String, light: bool) -> CmdResult<bool> {
    look.blur.store(blur, Relaxed);
    let opacity = if opacity.is_finite() { opacity.clamp(MIN_OPACITY, 1.0) } else { 1.0 };
    look.opacity.store(opacity.to_bits(), Relaxed);
    look.back.store(colour(&back).unwrap_or(BACK), Relaxed);
    if look.light.swap(light, Relaxed) != light {
        window.set_theme(Some(if light { tauri::Theme::Light } else { tauri::Theme::Dark })).map_err(|e| e.to_string())?;
    }
    apply(&window, &look).map_err(|e| e.to_string())?;
    Ok(CLEAR_PAGE.load(Relaxed))
}

/// "#1d1d1f" as 0x1d1d1f.
fn colour(hex: &str) -> Option<u32> {
    let digits = hex.strip_prefix('#').filter(|d| d.len() == 6)?;
    u32::from_str_radix(digits, 16).ok()
}

/// Called on every resize, which includes going in and out of full screen,
/// and on focus changes (macOS can give up on full screen without a resize).
/// Going in, tauri reports full screen as the animation starts, so the window
/// goes solid first; coming out, it reports it when the animation ends.
/// Focus also comes back after a visit to macOS's settings, where Reduce
/// Transparency may have changed.
pub fn check_full_screen<R: Runtime>(window: &WebviewWindow<R>) {
    let look = window.state::<LookState>();
    let full = window.is_fullscreen().unwrap_or(false);
    let full_changed = look.full_screen.swap(full, Relaxed) != full;
    if full_changed {
        // The page's bar makes room for the window buttons, or takes it back.
        let _ = window.emit("full-screen", full);
    }
    let reduced = reduce_transparency();
    let reduced_changed = look.reduced.swap(reduced, Relaxed) != reduced;
    if reduced_changed {
        let _ = window.emit("reduce-transparency", reduced);
    }
    if reduced_changed || full_changed {
        if let Err(e) = apply(window, &look) {
            tracing::warn!("window look: {e}");
        }
    }
}

/// For a page that has just (re)loaded; after that it hears of changes.
#[tauri::command]
pub fn is_full_screen(look: tauri::State<'_, LookState>) -> bool {
    look.full_screen.load(Relaxed)
}

/// Reduce Transparency, for a page that has just (re)loaded.
#[tauri::command]
pub fn reduces_transparency(look: tauri::State<'_, LookState>) -> bool {
    look.reduced.load(Relaxed)
}

/// View > Fill Screen (⌃⌘F): the window fills the screen as an ordinary
/// window (menu bar and Dock stay), so transparent mode keeps working. Press
/// again for the size it had before. From macOS full screen (the green
/// button, which goes solid as above) it leaves full screen and fills.
pub fn toggle_fill_screen<R: Runtime>(window: &WebviewWindow<R>) {
    let result = if window.is_fullscreen().unwrap_or(false) {
        let w = window.clone();
        // Fill once macOS has finished animating out of full screen; tauri
        // reports it left full screen when the animation ends.
        std::thread::spawn(move || {
            for _ in 0..50 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if !w.is_fullscreen().unwrap_or(true) {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    if let Err(e) = w.maximize() {
                        tracing::warn!("fill screen: {e}");
                    }
                    return;
                }
            }
        });
        window.set_fullscreen(false)
    } else if window.is_maximized().unwrap_or(false) {
        window.unmaximize()
    } else {
        window.maximize()
    };
    if let Err(e) = result {
        tracing::warn!("fill screen: {e}");
    }
}

/// The file of an icon picked in Appearance > App icon, named "finish-colour"
/// (icons/colours, drawn by icons/source/make-icons.js). Cyan glass is the
/// app's own icon, so it has none, and neither has an unknown name.
fn icon_file(icons: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    let plain = !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    Some(icons.join(format!("{name}.icns"))).filter(|f| plain && f.is_file())
}

/// Shows the app icon in another finish or colour in the Dock and the app
/// switcher. The app on disk isn't changed: that would break its signature,
/// and macOS ties the folder access you gave it to that. While the app is
/// closed, its Dock plug-in shows the same icon (dock/DockIcon.m); Finder
/// keeps cyan glass.
#[tauri::command]
pub fn set_app_icon(app: tauri::AppHandle, name: String) -> CmdResult<()> {
    let icons = app.path().resource_dir().map_err(|e| e.to_string())?.join("icons");
    let file = icon_file(&icons, &name);
    let saved = file.is_some().then_some(name);
    let icon = file.map(std::fs::read).transpose().map_err(|e| format!("app icon: {e}"))?;
    // `npm run dev` has no app bundle to take its own icon from.
    let icon = icon.or_else(|| tauri::is_dev().then(|| include_bytes!("../icons/icon.icns").to_vec()));
    let id = app.config().identifier.clone();
    app.run_on_main_thread(move || {
        show_icon(icon.as_deref());
        tell_dock(&id, saved.as_deref());
    })
    .map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn show_icon(icon: Option<&[u8]>) {
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    let Some(main) = MainThreadMarker::new() else { return };
    let image = icon.and_then(|bytes| NSImage::initWithData(NSImage::alloc(), &objc2_foundation::NSData::with_bytes(bytes)));
    if icon.is_some() && image.is_none() {
        tracing::warn!("app icon: couldn't read the image");
    }
    // SAFETY: AppKit takes no image to mean the app's own icon.
    unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(image.as_deref()) };
}

/// Saves the icon's name where the Dock plug-in reads it, and tells it to look.
#[cfg(target_os = "macos")]
fn tell_dock(id: &str, name: Option<&str>) {
    use objc2_foundation::{ns_string, NSDistributedNotificationCenter, NSString, NSUserDefaults};
    let saved = NSUserDefaults::standardUserDefaults();
    let key = ns_string!("DockIcon");
    match name {
        // SAFETY: a string is a kind of value the defaults can hold.
        Some(name) => unsafe { saved.setObject_forKey(Some(&NSString::from_str(name)), key) },
        None => saved.removeObjectForKey(key),
    }
    saved.synchronize();
    let news = NSString::from_str(&format!("{id}.dock-icon"));
    // SAFETY: a plain notice, with nothing attached.
    unsafe { NSDistributedNotificationCenter::defaultCenter().postNotificationName_object_userInfo_deliverImmediately(&news, None, None, true) };
}

/// Only macOS has a Dock icon to change.
#[cfg(not(target_os = "macos"))]
fn show_icon(_icon: Option<&[u8]>) {}
#[cfg(not(target_os = "macos"))]
fn tell_dock(_id: &str, _name: Option<&str>) {}

/// The View menu gets our Fill Screen item on ⌃⌘F, so macOS mustn't add its
/// own "Enter Full Screen" item there with the same shortcut. Call this
/// before the app starts.
pub fn no_auto_full_screen_item() {
    #[cfg(target_os = "macos")]
    objc2_foundation::NSUserDefaults::standardUserDefaults()
        .setBool_forKey(false, objc2_foundation::ns_string!("NSFullScreenMenuItemEverywhere"));
}

/// Keep quotes and dashes as typed: macOS would turn them curly, which breaks
/// commands and code in a message. Call this before the app starts.
pub fn plain_quotes() {
    #[cfg(target_os = "macos")]
    for key in [objc2_foundation::ns_string!("WebAutomaticQuoteSubstitutionEnabled"), objc2_foundation::ns_string!("WebAutomaticDashSubstitutionEnabled")] {
        objc2_foundation::NSUserDefaults::standardUserDefaults().setBool_forKey(false, key);
    }
}

#[cfg(test)]
mod tests {
    use super::{colour, icon_file, wanted, BACK};

    #[test]
    fn solid_in_full_screen_and_hidden_until_loaded() {
        assert_eq!(wanted(0.7, false, true), (0.7, true));
        assert_eq!(wanted(0.7, true, true), (1.0, false));
        assert_eq!(wanted(1.0, false, true), (1.0, false));
        assert_eq!(wanted(1.0, false, false).0, 0.0);
    }

    #[test]
    fn reads_the_page_background() {
        assert_eq!(colour("#1d1d1f"), Some(BACK));
        assert_eq!((colour("red"), colour("#fff")), (None, None));
    }

    /// Every icon in the Appearance panel has its file, and it's a whole .icns.
    #[test]
    fn every_icon_choice_has_a_file() {
        let icons = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("icons/colours");
        let ui = include_str!("../../ui/src/components/Appearance.tsx");
        let finishes: Vec<&str> = ui.lines().filter(|l| l.contains("finish: true")).filter_map(|l| l.split('"').nth(1)).collect();
        let kit: serde_json::Value = serde_json::from_str(include_str!("../../ui/src/exarca-kit/values.json")).unwrap();
        let colours: Vec<&str> = kit["icon_order"].as_array().unwrap().iter().filter_map(|c| c.as_str()).collect();
        assert_eq!((colours.len(), finishes.len()), (14, 3), "{colours:?} {finishes:?}");
        for finish in finishes {
            for colour in &colours {
                let name = format!("{finish}-{colour}");
                if name == "glass-cyan" {
                    assert!(icon_file(&icons, &name).is_none());
                    continue;
                }
                let icon = std::fs::read(icon_file(&icons, &name).unwrap_or_else(|| panic!("no icon for {name}"))).unwrap();
                assert_eq!(&icon[..4], b"icns", "{name}");
                assert_eq!(u32::from_be_bytes(icon[4..8].try_into().unwrap()) as usize, icon.len(), "{name}");
            }
        }
        assert_eq!(std::fs::read_dir(&icons).unwrap().filter(|f| f.as_ref().unwrap().path().extension().is_some_and(|e| e == "icns")).count(), 14 * 3 - 1);
        assert!(icon_file(&icons, "../icon").is_none());
    }
}
