//! Checks of the page and its link to Rust, run inside the app: only in
//! builds with the `proof` feature, and only with EXARCA_PROOF set to the
//! file for the results. Compare the two ways to show the page with
//! EXARCA_PAGE_FADE=1 (see look::choose_page).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use tauri::{Emitter, WebviewWindow};

static STARTED: AtomicBool = AtomicBool::new(false);
static MARKS: AtomicU32 = AtomicU32::new(0);

pub fn start(window: &WebviewWindow) {
    if std::env::var_os("EXARCA_PROOF").is_none() || STARTED.swap(true, Relaxed) {
        return;
    }
    backdrop(window);
    let level = std::env::var("EXARCA_PROOF_LEVEL").ok().and_then(|v| v.parse::<u8>().ok()).map_or("null".into(), |v| v.to_string());
    let script = if std::env::var_os("EXARCA_PROOF_SLIDER").is_some() { include_str!("proof-slider.js") } else { include_str!("proof.js") };
    let script = script.replace("__LEVEL__", &level).replace("__BLUR__", if std::env::var_os("EXARCA_PROOF_NO_BLUR").is_some() { "false" } else { "true" });
    let w = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        if let Err(e) = w.eval(&script) {
            tracing::warn!("proof: {e}");
        }
    });
}

/// EXARCA_PROOF_BACKDROP: a picture to show behind the window, filling the
/// screen, so the glass can be judged without changing the wallpaper.
/// Also writes where the window is, for a picture of it with what's behind.
fn backdrop(window: &WebviewWindow) {
    if let (Some(path), Ok(at), Ok(size), Ok(scale)) = (std::env::var_os("EXARCA_PROOF"), window.outer_position(), window.outer_size(), window.scale_factor()) {
        let (at, size) = (at.to_logical::<i32>(scale), size.to_logical::<i32>(scale));
        let mut path = path;
        path.push(".rect");
        let _ = std::fs::write(path, format!("{},{},{},{}", at.x, at.y, size.width, size.height));
    }
    #[cfg(target_os = "macos")]
    if let Ok(picture) = std::env::var("EXARCA_PROOF_BACKDROP") {
        let _ = window.with_webview(move |w| {
            use objc2::{AllocAnyThread, MainThreadOnly};
            use objc2_app_kit::{NSBackingStoreType, NSImage, NSImageScaling, NSImageView, NSWindow, NSWindowOrderingMode, NSWindowStyleMask};
            let Some(main) = objc2::MainThreadMarker::new() else { return };
            // SAFETY: as in look::fade_page.
            let win = unsafe { &*w.ns_window().cast::<NSWindow>() };
            let (Some(screen), Some(image)) = (win.screen(), NSImage::initWithContentsOfFile(NSImage::alloc(), &objc2_foundation::NSString::from_str(&picture))) else {
                tracing::warn!("proof: no backdrop");
                return;
            };
            // SAFETY: on the main thread; it isn't released on close, so it can be kept.
            let back = unsafe {
                let back = NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(main), screen.frame(), NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false);
                back.setReleasedWhenClosed(false);
                back
            };
            let view = NSImageView::imageViewWithImage(&image, main);
            view.setImageScaling(NSImageScaling::ScaleAxesIndependently);
            back.setContentView(Some(&view));
            back.setIgnoresMouseEvents(true);
            back.orderWindow_relativeTo(NSWindowOrderingMode::Below, win.windowNumber());
            std::mem::forget(back);
        });
    }
}

#[tauri::command]
pub fn proof_report(text: String) -> Result<u32, String> {
    let path = std::env::var_os("EXARCA_PROOF").ok_or("not asked for")?;
    std::fs::write(path, text).map_err(|e| e.to_string())?;
    Ok(MARKS.load(Relaxed))
}

#[tauri::command]
pub fn proof_echo(text: String) -> String {
    text
}

/// Counts calls: the checks try to reach it in ways that must fail.
#[tauri::command]
pub fn proof_mark() -> u32 {
    MARKS.fetch_add(1, Relaxed) + 1
}

#[tauri::command]
pub fn proof_burst(window: WebviewWindow, count: u32) {
    std::thread::spawn(move || {
        for n in 0..count {
            let _ = window.emit("proof-burst", n);
        }
    });
}

/// Sends the app's own window one mouse event ("down", "drag" or "up") at
/// (x, y) from its top left. No other app sees it.
#[tauri::command]
pub fn proof_mouse(window: WebviewWindow, kind: String, x: f64, y: f64) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    window
        .with_webview(move |w| {
            use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSWindow};
            let Some(main) = objc2::MainThreadMarker::new() else { return };
            // SAFETY: as in look::fade_page.
            let win = unsafe { &*w.ns_window().cast::<NSWindow>() };
            let kind = match kind.as_str() {
                "down" => {
                    win.makeKeyAndOrderFront(None);
                    NSEventType::LeftMouseDown
                }
                "drag" => NSEventType::LeftMouseDragged,
                _ => NSEventType::LeftMouseUp,
            };
            let at = objc2_foundation::NSPoint::new(x, win.frame().size.height - y);
            let time = objc2_foundation::NSProcessInfo::processInfo().systemUptime();
            let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind, at, NSEventModifierFlags::empty(), time, win.windowNumber(), None, 0, 1, 1.0,
            );
            if let Some(event) = event {
                NSApplication::sharedApplication(main).postEvent_atStart(&event, false);
            }
        })
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "macos"))]
    let _ = (window, kind, x, y);
    Ok(())
}

/// Sends the app's own window a click at (x, y) from its top left, then keys:
/// "tab", "cmd+," or one letter. No other app sees them.
#[tauri::command]
pub fn proof_keys(window: WebviewWindow, click: Option<(f64, f64)>, keys: Vec<String>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    window
        .with_webview(move |w| {
            use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSWindow};
            use objc2_foundation::{NSPoint, NSString};
            let Some(main) = objc2::MainThreadMarker::new() else { return };
            // SAFETY: as in look::fade_page.
            let win = unsafe { &*w.ns_window().cast::<NSWindow>() };
            win.makeKeyAndOrderFront(None);
            let app = NSApplication::sharedApplication(main);
            let number = win.windowNumber();
            if let Some((x, y)) = click {
                let at = NSPoint::new(x, win.frame().size.height - y);
                for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
                    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                        kind, at, NSEventModifierFlags::empty(), 0.0, number, None, 0, 1, 1.0,
                    );
                    if let Some(event) = event {
                        app.postEvent_atStart(&event, false);
                    }
                }
            }
            for key in keys {
                let (text, code, flags) = match key.as_str() {
                    "tab" => ("\t", 48, NSEventModifierFlags::empty()),
                    "cmd+," => (",", 43, NSEventModifierFlags::Command),
                    letter => (letter, 0, NSEventModifierFlags::empty()),
                };
                let text = NSString::from_str(text);
                for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
                    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                        kind, NSPoint::new(0.0, 0.0), flags, 0.0, number, None, &text, &text, false, code,
                    );
                    if let Some(event) = event {
                        app.postEvent_atStart(&event, false);
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "macos"))]
    let _ = (window, click, keys);
    Ok(())
}
